#!/usr/bin/env python3
"""THIRD_PARTY_LICENSES and the SPDX 2.3 SBOMs of a release (ADR-037, ADR-042).

    python3 scripts/third_party.py --version 0.1.0 --created 2026-12-27T00:00:00Z \\
        --llvm-license LICENSE.TXT --clang-headers .release-llvm/lib/clang/18/include \\
        --out release-files

One THIRD_PARTY_LICENSES for the four hosts (each entry names the hosts it is in)
and one `lcm-<version>-<host>.sbom.spdx.json` per host. Standard library only; no
network. The inputs are the ones of scripts/license-audit.py (`cargo metadata`,
`cargo tree` for the host's target, through scripts/rust_deps.py) and the fixed list
of the C++ side and the runtimes in third-party/components.json. Only what ends up
in the executable of a host is listed: not the build-time crates (proc-macros and
build scripts), the tests' dependencies or the development tools.

The license texts come from where the code does: the Cargo registry's crates, the
LICENSE.TXT of the LLVM source the release builds, the notices of the Clang headers
that are embedded, the Rust toolchain, and third-party/licenses. A crate whose
license text cannot be found stops the generation. The output is deterministic.
"""

import argparse
import dataclasses
import hashlib
import json
import pathlib
import re
import subprocess
import sys
import tomllib

import rust_deps

ROOT = rust_deps.ROOT
COMPONENTS = ROOT / "third-party" / "components.json"
TEXTS = ROOT / "third-party" / "licenses"
REPOSITORY = "https://github.com/tya5/legacy-c-metrics"

# host name -> Rust target triple (ADR-005)
HOSTS = {
    "linux-x86_64": "x86_64-unknown-linux-gnu",
    "windows-x86_64": "x86_64-pc-windows-msvc",
    "macos-x86_64": "x86_64-apple-darwin",
    "macos-arm64": "aarch64-apple-darwin",
}

# The licenses a crate of the release may be under, in the order of choice among
# alternatives (ADR-042: MIT wherever it is offered; Apache-2.0 only when it is the
# only choice, as its NOTICE terms are heavier).
PREFERENCE = ["MIT", "Zlib", "BSD-3-Clause", "BSD-2-Clause", "ISC", "0BSD", "Unlicense", "Apache-2.0"]
# What the text of each license must contain, and the words that name its file.
MARKERS = {
    "MIT": ("permission is hereby granted", ["mit"]),
    "Apache-2.0": ("apache license", ["apache"]),
    "Zlib": ("altered source versions", ["zlib"]),
    "BSD-3-Clause": ("redistribution and use", ["bsd"]),
    "BSD-2-Clause": ("redistribution and use", ["bsd"]),
    "ISC": ("permission to use, copy", ["isc"]),
    "0BSD": ("permission to use, copy, modify", ["0bsd"]),
    "Unlicense": ("unencumbered", ["unlicense"]),
}


class GenerationError(Exception):
    """An input is missing or not as the release needs it."""


@dataclasses.dataclass
class Crate:
    name: str
    version: str
    declared: str  # the `license` of Cargo.toml
    directory: pathlib.Path
    hosts: list
    checksum: str | None


@dataclasses.dataclass
class Entry:
    """One thing that is in the executable of at least one host."""

    key: str  # a name for the SBOM: unique among the entries
    name: str
    version: str | None
    declared: str  # SPDX expression as the component declares it
    chosen: str  # the expression it is distributed under
    hosts: list
    link: str  # "static" | "contains"
    texts: list  # [(label, text)]
    copyright: str | None = None
    comment: str | None = None
    purl: str | None = None
    download: str | None = None
    checksum: tuple | None = None  # (algorithm, hex)


# --- licenses ----------------------------------------------------------------


def normalize_expression(expression):
    """The SPDX form of a Cargo `license` ("MIT/Apache-2.0" is "MIT OR Apache-2.0")."""
    return " OR ".join(part.strip() for part in expression.replace("/", " OR ").split(" OR "))


def choose(expression):
    """The expression a crate is distributed under: of `A OR B` the first of PREFERENCE,
    every part of `A AND B`. Anything else is not decided here."""
    expression = normalize_expression(expression)
    parts = [p.strip() for p in expression.split(" AND ")]
    chosen = []
    for part in parts:
        part = part.strip("() ")
        alternatives = [a.strip("() ") for a in part.split(" OR ")]
        for license_ in PREFERENCE:
            if license_ in alternatives:
                chosen.append(license_)
                break
        else:
            raise GenerationError(f"no license of the release's list in `{expression}`")
    return " AND ".join(chosen)


def clean(text):
    """A text with LF line ends and without trailing blanks."""
    lines = [line.rstrip() for line in text.replace("\r\n", "\n").replace("\r", "\n").split("\n")]
    return "\n".join(lines).strip("\n") + "\n"


def crate_texts(crate, chosen):
    """[(file name, text)]: the text of each license the crate is distributed under,
    from the crate's own source."""
    files = {
        name: (crate.directory / name)
        for name in rust_deps.license_files({"manifest_path": str(crate.directory / "Cargo.toml")})
    }
    found = []
    for license_ in chosen.split(" AND "):
        marker, words = MARKERS[license_]
        by_name = [n for n in sorted(files) if any(w in n.lower() for w in words)]
        # A single license file with no license in its name is the crate's license.
        plain = [n for n in sorted(files) if not n.lower().startswith("notice")]
        for name in by_name or (plain if len(plain) == 1 else []):
            text = clean(files[name].read_text(encoding="utf-8", errors="replace"))
            if text.strip() and marker in text.lower():
                found.append((name, text))
                break
        else:
            raise GenerationError(
                f"{crate.name} {crate.version}: the full text of {license_} is not in its source "
                f"(license files: {', '.join(sorted(files)) or 'none'})"
            )
    return found


def header_block(text):
    """The comments at the start of a source file, up to the first code."""
    blocks = []
    while True:
        text = text.lstrip()
        if text.startswith("/*") and "*/" in text:
            end = text.index("*/") + 2
            blocks.append(text[:end])
            text = text[end:]
        elif text.startswith("//"):
            lines = []
            while text.startswith("//"):
                line, _, text = text.partition("\n")
                lines.append(line)
            blocks.append("\n".join(lines))
        else:
            return "\n".join(blocks)


def block_text(block):
    """The words of a comment, without its marks and rules."""
    lines = []
    for line in block.split("\n"):
        if "===" in line or re.fullmatch(r"[\s/*#-]*", line) and lines and not lines[-1]:
            continue
        line = re.sub(r"^\s*(/\*+|\*+/|\*|//)\s?", "", line)
        line = re.sub(r"\s*\*+/\s*$", "", line)
        lines.append(line.rstrip())
    return "\n".join(lines).strip("\n") + "\n"


def clang_header_notices(directory):
    """[(files, text)] for the headers whose notice is not the LLVM license, grouped by
    the notice; and [(file, note)] for those that carry a copyright line only or
    nothing."""
    directory = pathlib.Path(directory)
    groups, others = {}, {}
    for path in sorted(p for p in directory.rglob("*") if p.is_file()):
        name = path.relative_to(directory).as_posix()
        block = header_block(path.read_text(encoding="utf-8", errors="replace"))
        lowered = block.lower()
        if "apache license" in lowered:
            continue
        if "permission is hereby granted" in lowered:
            groups.setdefault(clean(block_text(block)), []).append(name)
        else:
            lines = [
                re.sub(r"[\s/*]+$", "", re.sub(r"^[\s/*]+", "", l))
                for l in block.split("\n")
                if "copyright" in l.lower() or "(c)" in l.lower()
            ]
            others[name] = "; ".join(l for l in lines if l) or "no notice in the file"
    return (
        sorted(((sorted(files), text) for text, files in groups.items()), key=lambda g: g[0]),
        sorted(others.items()),
    )


def header_entry_texts(directory):
    groups, others = clang_header_notices(directory)
    texts = []
    for files, text in groups:
        texts.append((f"Notice of {len(files)} header files: {', '.join(files)}", text))
    if others:
        texts.append(
            ("Headers with a copyright line only, or no notice of their own",
             "".join(f"{name}: {note}\n" for name, note in others))
        )
    return texts


# --- inputs ------------------------------------------------------------------


def rust_crates():
    """The crates linked into `lcm` on at least one host, with the hosts."""
    packages, _, where = rust_deps.classify()
    lock = tomllib.loads((ROOT / "Cargo.lock").read_text(encoding="utf-8"))
    checksums = {(p["name"], p["version"]): p.get("checksum") for p in lock["package"]}
    by_triple = {triple: host for host, triple in HOSTS.items()}
    crates = []
    for key, package in sorted(packages.items()):
        hosts = sorted(by_triple[t] for t, c in where.get(key, {}).items() if c == "binary")
        if not hosts:
            continue
        if package["license"] is None:
            raise GenerationError(f"{key[0]} {key[1]}: no `license` in Cargo.toml")
        crates.append(
            Crate(key[0], key[1], package["license"],
                  pathlib.Path(package["manifest_path"]).parent, hosts, checksums.get(key))
        )
    return crates


def rust_toolchain():
    """(the version of the pinned toolchain, the directory of its license texts)."""
    channel = tomllib.loads((ROOT / "rust-toolchain.toml").read_text())["toolchain"]["channel"]
    done = subprocess.run(["rustc", "--print", "sysroot"], capture_output=True, text=True, cwd=ROOT)
    if done.returncode != 0:
        raise GenerationError(f"rustc --print sysroot: {done.stderr}")
    return channel, pathlib.Path(done.stdout.strip()) / "share" / "doc" / "rust" / "licenses"


@dataclasses.dataclass
class Sources:
    """The texts that come from the build rather than from the repository."""

    llvm_license: str
    clang_headers: pathlib.Path
    rust_version: str
    rust_licenses: pathlib.Path


def read_text_file(path):
    path = pathlib.Path(path)
    if not path.is_file():
        raise GenerationError(f"{path}: no such file")
    text = clean(path.read_text(encoding="utf-8"))
    if not text.strip():
        raise GenerationError(f"{path}: the license text is empty")
    return text


def crate_file_version(crates, spec):
    crate_name, relative, prefix = spec["from_crate_file"]
    for crate in crates:
        if crate.name == crate_name:
            line = next(
                (l for l in (crate.directory / relative).read_text().split("\n") if l.startswith(prefix)),
                None,
            )
            match = re.search(r'"([^"]+)"', line or "")
            if not match:
                raise GenerationError(f"{crate_name}/{relative}: no `{prefix}`")
            return match[1]
    raise GenerationError(f"{crate_name} is not linked into lcm")


def build_entries(crates, document, sources):
    """Every Entry of the release, crates and fixed components, sorted by name."""
    entries = []
    for crate in crates:
        chosen = choose(crate.declared)
        texts = crate_texts(crate, chosen)
        entries.append(
            Entry(
                f"{crate.name}-{crate.version}", crate.name, crate.version, normalize_expression(crate.declared), chosen,
                crate.hosts, "static", texts,
                purl=f"pkg:cargo/{crate.name}@{crate.version}",
                download=f"https://static.crates.io/crates/{crate.name}/{crate.name}-{crate.version}.crate",
                checksum=("SHA256", crate.checksum) if crate.checksum else None,
            )
        )
    for component in document["components"]:
        hosts = sorted(HOSTS) if component["hosts"] == "all" else sorted(component["hosts"])
        unknown = set(hosts) - set(HOSTS)
        if unknown:
            raise GenerationError(f"{component['id']}: unknown hosts {sorted(unknown)}")
        version = component["version"]
        if isinstance(version, dict) and "from_crate_file" in version:
            version = crate_file_version(crates, version)
        elif isinstance(version, dict):
            version = sources.rust_version
        texts = []
        for text in component["texts"]:
            if "file" in text:
                texts.append((text["file"], read_text_file(TEXTS / text["file"])))
            elif "inline" in text:
                texts.append(("", clean(text["inline"])))
            elif text["source"] == "llvm-license":
                texts.append(("LICENSE.TXT of the LLVM source", clean(sources.llvm_license)))
            elif text["source"] == "clang-headers":
                texts.extend(header_entry_texts(sources.clang_headers))
            elif text["source"] == "rust-mit":
                texts.append(("MIT", read_text_file(sources.rust_licenses / "MIT.txt")))
            else:
                raise GenerationError(f"{component['id']}: unknown text source {text}")
        # The Clang headers have a text of their own only where a header differs from the
        # LLVM license (listed with llvm-clang); every other component must carry its text.
        only_headers = all(t.get("source") == "clang-headers" for t in component["texts"])
        if (not texts and not only_headers) or any(not body.strip() for _, body in texts):
            raise GenerationError(f"{component['id']}: a component without its license text cannot be distributed")
        download = document[component["download"]] if "download" in component else None
        entries.append(
            Entry(
                component["id"], component["name"], version, component["license"], component["chosen"], hosts,
                component["link"], texts, component.get("copyright"), component.get("comment"),
                download=download["url"] if download else None,
                checksum=("SHA256", download["sha256"]) if download else None,
            )
        )
    return sorted(entries, key=lambda e: (e.name.lower(), e.version or ""))


# --- THIRD_PARTY_LICENSES ----------------------------------------------------


def host_list(hosts):
    return "all four hosts" if sorted(hosts) == sorted(HOSTS) else ", ".join(sorted(hosts))


def render_licenses(version, entries):
    out = [
        f"THIRD-PARTY LICENSES of lcm {version}",
        "",
        "lcm is distributed under the MIT License (the file LICENSE). The executable of each",
        "host contains the third-party code below, under the licenses below; the hosts are",
        "linux-x86_64, windows-x86_64, macos-x86_64 and macos-arm64. Each entry names the",
        "hosts it is in. Nothing that is only used to build lcm or to test it is listed.",
        "Generated by scripts/third_party.py (ADR-037, ADR-042).",
        "",
        "1. Choices between licenses",
        "",
    ]
    choices = {}
    for entry in entries:
        if " OR " in entry.declared:
            choices.setdefault((entry.declared, entry.chosen), []).append(entry.name)
    for (declared, chosen), names in sorted(choices.items()):
        out.append(f"  {declared}  ->  {chosen}")
        out.append("    " + ", ".join(sorted(set(names))))
    out += ["", "2. Contents", ""]
    width = min(max(len(e.name) for e in entries), 40)
    for entry in entries:
        out.append(
            f"  {entry.name.ljust(width)}  {(entry.version or '-').ljust(10)}  "
            f"{entry.chosen}  [{host_list(entry.hosts)}]"
        )
    out += ["", "3. License texts"]
    groups = {}
    for entry in entries:
        for label, text in entry.texts:
            groups.setdefault((label if label.startswith(("Notice", "Headers")) else "", text), []).append(
                (entry, label)
            )
    ordered = sorted(groups.items(), key=lambda g: (g[1][0][0].name.lower(), g[1][0][0].version or "", g[0][0]))
    rule = "=" * 78
    for (_, text), members in ordered:
        out += ["", rule]
        for entry, label in sorted(members, key=lambda m: (m[0].name.lower(), m[0].version or "")):
            line = f"{entry.name} {entry.version or ''}".rstrip()
            line += f" -- {entry.chosen} -- [{host_list(entry.hosts)}]"
            out.append(line)
            if entry.copyright:
                out.append(f"  Copyright: {entry.copyright}")
            if entry.comment:
                out.append(f"  {entry.comment}")
            if label:
                out.append(f"  {label}")
        out += [rule, "", text.rstrip("\n")]
    return "\n".join(out) + "\n"


# --- SBOM --------------------------------------------------------------------


def spdx_id(key):
    return "SPDXRef-Package-" + re.sub(r"[^A-Za-z0-9.-]", "-", key)


def render_sbom(version, host, entries, created, license_refs):
    if host not in HOSTS:
        raise GenerationError(f"unknown host {host}")
    root_id = "SPDXRef-Package-lcm"
    name = f"lcm-{version}-{host}"
    packages = [
        {
            "SPDXID": root_id,
            "name": "lcm",
            "versionInfo": version,
            "downloadLocation": f"git+{REPOSITORY}.git@v{version}",
            "filesAnalyzed": False,
            "licenseConcluded": "MIT",
            "licenseDeclared": "MIT",
            "copyrightText": "NOASSERTION",
        }
    ]
    relationships = [
        {"spdxElementId": "SPDXRef-DOCUMENT", "relationshipType": "DESCRIBES", "relatedSpdxElement": root_id}
    ]
    used, seen = set(), {root_id}
    for entry in sorted((e for e in entries if host in e.hosts), key=lambda e: (e.name, e.version or "")):
        identifier = spdx_id(entry.key)
        if identifier in seen:
            raise GenerationError(f"two packages named {identifier}")
        seen.add(identifier)
        package = {
            "SPDXID": identifier,
            "name": entry.name,
            "downloadLocation": entry.download or "NOASSERTION",
            "filesAnalyzed": False,
            "licenseConcluded": entry.chosen,
            "licenseDeclared": entry.declared,
            "copyrightText": entry.copyright and f"Copyright {entry.copyright}" or "NOASSERTION",
        }
        if entry.version:
            package["versionInfo"] = entry.version
        if entry.checksum:
            package["checksums"] = [{"algorithm": entry.checksum[0], "checksumValue": entry.checksum[1]}]
        if entry.purl:
            package["externalRefs"] = [
                {"referenceCategory": "PACKAGE-MANAGER", "referenceType": "purl", "referenceLocator": entry.purl}
            ]
        if entry.comment:
            package["comment"] = entry.comment
        packages.append(package)
        used.update(re.findall(r"LicenseRef-[A-Za-z0-9.-]+", f"{entry.chosen} {entry.declared}"))
        relationships.append(
            {
                "spdxElementId": root_id,
                "relationshipType": "CONTAINS" if entry.link == "contains" else "STATIC_LINK",
                "relatedSpdxElement": identifier,
            }
        )
    refs = [
        {"licenseId": ref, "name": ref, "extractedText": license_refs[ref]}
        for ref in sorted(used)
    ]
    missing = used - set(license_refs)
    if missing:
        raise GenerationError(f"license references without a description: {sorted(missing)}")
    document = {
        "spdxVersion": "SPDX-2.3",
        "dataLicense": "CC0-1.0",
        "SPDXID": "SPDXRef-DOCUMENT",
        "name": name,
        "documentNamespace": f"{REPOSITORY}/releases/download/v{version}/{name}.sbom.spdx.json",
        "creationInfo": {"created": created, "creators": ["Tool: lcm-scripts-third_party.py"]},
        "packages": packages,
        "relationships": relationships,
    }
    if refs:
        document["hasExtractedLicensingInfos"] = refs
    return json.dumps(document, indent=2, ensure_ascii=False, sort_keys=True) + "\n"


# --- command line ------------------------------------------------------------


def generate(version, created, sources, out_directory, crates=None, document=None):
    document = document or json.loads(COMPONENTS.read_text(encoding="utf-8"))
    crates = rust_crates() if crates is None else crates
    entries = build_entries(crates, document, sources)
    out_directory = pathlib.Path(out_directory)
    out_directory.mkdir(parents=True, exist_ok=True)
    written = {"THIRD_PARTY_LICENSES": render_licenses(version, entries)}
    for host in sorted(HOSTS):
        written[f"lcm-{version}-{host}.sbom.spdx.json"] = render_sbom(
            version, host, entries, created, document["license_refs"]
        )
    for name, content in written.items():
        (out_directory / name).write_text(content, encoding="utf-8", newline="\n")
    return sorted(written)


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--version", required=True)
    parser.add_argument("--created", required=True, help="the SBOMs' creation time, UTC (the commit's)")
    parser.add_argument("--llvm-license", required=True, help="LICENSE.TXT of the LLVM source")
    parser.add_argument("--clang-headers", required=True, help="lib/clang/18/include of the release LLVM")
    parser.add_argument("--out", required=True)
    args = parser.parse_args()
    if not re.fullmatch(r"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ", args.created):
        parser.error("--created: YYYY-MM-DDThh:mm:ssZ")
    rust_version, rust_licenses = rust_toolchain()
    sources = Sources(
        read_text_file(args.llvm_license), pathlib.Path(args.clang_headers), rust_version, rust_licenses
    )
    try:
        for name in generate(args.version, args.created, sources, args.out):
            print(name)
    except GenerationError as error:
        sys.exit(f"third_party.py: {error}")


if __name__ == "__main__":
    main()
