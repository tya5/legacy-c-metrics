"""Tests of scripts/third_party.py (THIRD_PARTY_LICENSES and the SBOMs).

    python3 -m unittest discover -s scripts -p 'test_*.py'

Most tests build a small set of crates in a temporary directory; the test of what is
linked into `lcm` reads the real Cargo.lock (needs `cargo fetch --locked`).
"""

import json
import pathlib
import re
import tempfile
import unittest

import third_party
from third_party import Crate, GenerationError, Sources

MIT_TEXT = (
    'Permission is hereby granted, free of charge, to any person obtaining a copy of this '
    'software, to deal in the Software without restriction.\n'
)
APACHE_TEXT = "Apache License\nVersion 2.0, January 2004\n"


def write_crate(root, name, version, files, license_="MIT OR Apache-2.0", hosts=("linux-x86_64",)):
    directory = root / f"{name}-{version}"
    directory.mkdir(parents=True)
    (directory / "Cargo.toml").write_text(f'[package]\nname = "{name}"\n')
    for file_name, text in files.items():
        path = directory / file_name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text)
    return Crate(name, version, license_, directory, list(hosts), "00" * 32)


class Fixture(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = pathlib.Path(self.tmp.name)
        self.headers = self.root / "headers"
        self.headers.mkdir()
        (self.headers / "stddef.h").write_text("/* Part of the LLVM Project, Apache License v2.0 */\n")
        self.rust = self.root / "rust-licenses"
        self.rust.mkdir()
        (self.rust / "MIT.txt").write_text("MIT License\n\nCopyright (c) <year> <copyright holders>\n\n" + MIT_TEXT)
        self.sources = Sources("Apache License\nLLVM\n", self.headers, "1.2.3", self.rust)
        self.document = json.loads(third_party.COMPONENTS.read_text())

    def crates(self, where="crates"):
        c = self.root / where
        c.mkdir(exist_ok=True)
        return [
            write_crate(c, "alpha", "1.0.0", {"LICENSE-MIT": "Copyright (c) A\n" + MIT_TEXT, "LICENSE-APACHE": APACHE_TEXT}),
            write_crate(c, "beta", "2.0.0", {"LICENSE": "Copyright (c) B\n" + MIT_TEXT}, license_="MIT"),
            write_crate(c, "winonly", "0.1.0", {"LICENSE-MIT": MIT_TEXT}, hosts=("windows-x86_64",)),
            write_crate(
                c, "libsqlite3-sys", "0.9.9",
                {"LICENSE": MIT_TEXT, "sqlite3/sqlite3.h": '#define SQLITE_VERSION        "3.1.2"\n'},
                license_="MIT", hosts=sorted(third_party.HOSTS),
            ),
        ]


class Choice(unittest.TestCase):
    def test_dual_licenses_take_mit(self):
        for expression in ("MIT OR Apache-2.0", "Apache-2.0 OR MIT", "MIT/Apache-2.0", "Unlicense OR MIT",
                           "0BSD OR MIT OR Apache-2.0"):
            self.assertEqual(third_party.choose(expression), "MIT", expression)

    def test_a_license_without_a_choice_stays(self):
        self.assertEqual(third_party.choose("Zlib"), "Zlib")
        self.assertEqual(third_party.choose("Apache-2.0"), "Apache-2.0")
        self.assertEqual(third_party.choose("(MIT OR Apache-2.0) AND Zlib"), "MIT AND Zlib")

    def test_an_unknown_license_is_refused(self):
        with self.assertRaises(GenerationError):
            third_party.choose("GPL-3.0-only")


class Texts(Fixture):
    def test_the_text_of_the_chosen_license_is_the_one_distributed(self):
        entries = third_party.build_entries(self.crates(), self.document, self.sources)
        alpha = next(e for e in entries if e.name == "alpha")
        self.assertEqual(alpha.chosen, "MIT")
        self.assertEqual([label for label, _ in alpha.texts], ["LICENSE-MIT"])
        self.assertIn("Copyright (c) A", alpha.texts[0][1])

    def test_a_crate_without_the_text_of_its_license_stops_the_generation(self):
        crates = self.crates()
        crates.append(write_crate(self.root / "crates", "bare", "1.0.0", {"README.md": "no license here"}))
        with self.assertRaisesRegex(GenerationError, "bare 1.0.0: the full text of MIT"):
            third_party.build_entries(crates, self.document, self.sources)

    def test_an_empty_license_file_stops_the_generation(self):
        crates = self.crates()
        crates.append(write_crate(self.root / "crates", "hollow", "1.0.0", {"LICENSE": ""}, license_="MIT"))
        with self.assertRaisesRegex(GenerationError, "hollow 1.0.0"):
            third_party.build_entries(crates, self.document, self.sources)

    def test_an_empty_text_of_a_fixed_component_stops_the_generation(self):
        texts = self.root / "texts"
        texts.mkdir()
        for path in third_party.TEXTS.iterdir():
            (texts / path.name).write_bytes(path.read_bytes())
        (texts / "xxHash-BSD-2-Clause.txt").write_text("")
        original, third_party.TEXTS = third_party.TEXTS, texts
        self.addCleanup(setattr, third_party, "TEXTS", original)
        with self.assertRaisesRegex(GenerationError, "xxHash-BSD-2-Clause.txt: the license text is empty"):
            third_party.build_entries(self.crates(), self.document, self.sources)

    def test_every_fixed_license_text_of_the_repository_has_its_body(self):
        for path in third_party.TEXTS.iterdir():
            self.assertTrue(third_party.read_text_file(path).strip(), path.name)
        xxhash = third_party.read_text_file(third_party.TEXTS / "xxHash-BSD-2-Clause.txt")
        self.assertIn("Copyright (C) 2012-2021, Yann Collet", xxhash)
        self.assertIn("Redistributions in binary form must reproduce", xxhash)

    def test_a_license_file_that_is_not_the_license_stops_the_generation(self):
        crates = self.crates()
        crates.append(write_crate(self.root / "crates", "stub", "1.0.0", {"LICENSE": "see the website\n"}, license_="MIT"))
        with self.assertRaisesRegex(GenerationError, "stub 1.0.0"):
            third_party.build_entries(crates, self.document, self.sources)

    def test_the_license_listed_with_the_notice_of_each_header_group(self):
        (self.headers / "mit.h").write_text("/*=== mit.h - x ===\n * " + MIT_TEXT.strip() + "\n *===----===\n */\n")
        (self.headers / "mit2.h").write_text("/*=== mit2.h - y ===\n * " + MIT_TEXT.strip() + "\n *===----===\n */\n")
        (self.headers / "qc.h").write_text("/* (c) 2020 Qualcomm. All rights reserved. */\n#define X 1\n")
        (self.headers / "none.h").write_text("#define Y 1\n")
        groups, others = third_party.clang_header_notices(self.headers)
        self.assertEqual([files for files, _ in groups], [["mit.h", "mit2.h"]])
        self.assertEqual(
            others,
            [("none.h", "no notice in the file"), ("qc.h", "(c) 2020 Qualcomm. All rights reserved.")],
        )


class Output(Fixture):
    def entries(self, crates=None):
        return third_party.build_entries(crates or self.crates(), self.document, self.sources)

    def test_the_output_is_the_same_whatever_the_order_of_the_input(self):
        crates = self.crates()
        forward = self.entries(crates)
        backward = self.entries(list(reversed(crates)))
        self.assertEqual(
            third_party.render_licenses("0.1.0", forward), third_party.render_licenses("0.1.0", backward)
        )
        for host in third_party.HOSTS:
            self.assertEqual(
                third_party.render_sbom("0.1.0", host, forward, "2026-12-27T00:00:00Z", self.document["license_refs"]),
                third_party.render_sbom("0.1.0", host, backward, "2026-12-27T00:00:00Z", self.document["license_refs"]),
            )

    def test_the_files_do_not_depend_on_the_time_or_the_directory(self):
        outputs = []
        for name in ("a", "b"):
            directory = self.root / name
            third_party.generate("0.1.0", "2026-12-27T00:00:00Z", self.sources, directory,
                                 crates=self.crates(f"crates-{name}"),
                                 document=self.document)
            outputs.append({p.name: p.read_bytes() for p in directory.iterdir()})
        self.assertEqual(outputs[0], outputs[1])
        self.assertEqual(
            sorted(outputs[0]),
            ["THIRD_PARTY_LICENSES"] + [f"lcm-0.1.0-{h}.sbom.spdx.json" for h in sorted(third_party.HOSTS)],
        )

    def test_the_licenses_name_the_choices_and_the_hosts(self):
        text = third_party.render_licenses("0.1.0", self.entries())
        self.assertIn("MIT OR Apache-2.0  ->  MIT", text)
        self.assertIn("winonly", text)
        self.assertRegex(text, r"winonly\s+0\.1\.0\s+MIT\s+\[windows-x86_64\]")
        self.assertIn("SQLite (bundled by libsqlite3-sys)", text)
        self.assertRegex(text, r"SQLite \(bundled by libsqlite3-sys\)\s+3\.1\.2")
        self.assertIn("The author disclaims copyright", text)

    def test_the_sbom_of_a_host_has_what_that_host_links(self):
        entries = self.entries()
        sboms = {
            host: json.loads(third_party.render_sbom("0.1.0", host, entries, "2026-12-27T00:00:00Z",
                                                     self.document["license_refs"]))
            for host in third_party.HOSTS
        }
        names = {host: {p["name"] for p in doc["packages"]} for host, doc in sboms.items()}
        self.assertIn("winonly", names["windows-x86_64"])
        self.assertNotIn("winonly", names["linux-x86_64"])
        self.assertIn("libstdc++ (GCC runtime, linked statically)", names["linux-x86_64"])
        self.assertNotIn("libstdc++ (GCC runtime, linked statically)", names["macos-arm64"])
        for host, doc in sboms.items():
            self.assertEqual(doc["spdxVersion"], "SPDX-2.3")
            self.assertEqual(doc["name"], f"lcm-0.1.0-{host}")
            ids = [p["SPDXID"] for p in doc["packages"]]
            self.assertEqual(len(ids), len(set(ids)))
            for relationship in doc["relationships"]:
                self.assertIn(relationship["relatedSpdxElement"], ids)
            for package in doc["packages"]:
                for field in ("name", "downloadLocation", "licenseConcluded", "licenseDeclared", "copyrightText"):
                    self.assertIn(field, package)
            # Every LicenseRef an expression uses is described.
            used = set(re.findall(r"LicenseRef-[A-Za-z0-9.-]+", json.dumps(doc["packages"])))
            described = {r["licenseId"] for r in doc.get("hasExtractedLicensingInfos", [])}
            self.assertEqual(used, described)


class Release(unittest.TestCase):
    def test_the_crates_of_the_executable_are_not_the_build_time_ones(self):
        crates = {c.name: c for c in third_party.rust_crates()}
        # Proc-macros, build scripts and what they use are not distributed.
        for name in ("proc-macro2", "quote", "syn", "unicode-ident", "cmake", "cc", "pkg-config", "serde_derive"):
            self.assertNotIn(name, crates)
        for name in ("rusqlite", "libsqlite3-sys", "serde_json", "clap"):
            self.assertIn(name, crates)
        self.assertEqual(crates["windows-sys"].hosts, ["windows-x86_64"])
        self.assertEqual(crates["rusqlite"].hosts, sorted(third_party.HOSTS))

    def test_the_llvm_source_is_the_one_the_release_builds(self):
        script = (third_party.ROOT / "tests/ci/build-release-llvm.sh").read_text()
        document = json.loads(third_party.COMPONENTS.read_text())
        self.assertIn(f"sha256={document['llvm_source']['sha256']}\n", script)
        llvm = next(c for c in document["components"] if c["id"] == "llvm-clang")
        self.assertIn(f"version={llvm['version']}\n", script)
        self.assertIn(f"llvmorg-{llvm['version']}/llvm-project-{llvm['version']}.src.tar.xz",
                      document["llvm_source"]["url"])
        # The license text is fetched for that version.
        fetch = (third_party.ROOT / "tests/ci/fetch-llvm-license.sh").read_text()
        self.assertIn(f"version={llvm['version']}\n", fetch)


if __name__ == "__main__":
    unittest.main()
