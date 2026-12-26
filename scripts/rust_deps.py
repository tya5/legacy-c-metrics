"""Where each Rust crate of Cargo.lock ends up, for the four release hosts.

Shared by scripts/license-audit.py (the audit tables) and scripts/third_party.py
(THIRD_PARTY_LICENSES and the SBOMs), so that both read the same input.
Standard library only; needs `cargo` and the crate sources in the Cargo
registry (`cargo fetch --locked`).

For each crate and host triple the class is one of
  binary   linked into `lcm` (normal dependency, not through a proc-macro)
  build    runs at build time only: proc-macros and build-script dependencies
  dev      used by tests only
  other    in Cargo.lock, but not compiled for the host
"""

import collections
import json
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
TRIPLES = [
    "x86_64-pc-windows-msvc",
    "x86_64-unknown-linux-gnu",
    "x86_64-apple-darwin",
    "aarch64-apple-darwin",
]
CLASSES = ("binary", "build", "dev", "other")
LICENSE_FILE = re.compile(r"^(licen[sc]e|copying|notice|unlicense|copyright)", re.I)


def run(*args):
    done = subprocess.run(args, cwd=ROOT, capture_output=True, text=True)
    if done.returncode != 0:
        sys.exit(f"{' '.join(args)}\n{done.stderr}")
    return done.stdout


def tree(triple, edges, *extra):
    """The (name, version) pairs of `cargo tree`; those reached through a
    proc-macro are returned separately."""
    out = run(
        "cargo", "tree", "--locked", "--no-dedupe", "--prefix", "depth",
        "-e", edges, "--target", triple, "--format", "{p}", *extra,
    )
    reached, behind_macro = set(), set()
    macro_depth = None  # depth of the proc-macro whose subtree we are in
    for line in out.splitlines():
        m = re.match(r"(\d+)(\S+) v(\S+)(.*)", line)
        if not m:
            continue
        depth, name, version, rest = int(m[1]), m[2], m[3], m[4]
        if macro_depth is not None and depth <= macro_depth:
            macro_depth = None
        key = (name, version)
        if macro_depth is not None:
            behind_macro.add(key)
            continue
        if "(proc-macro)" in rest:
            # A proc-macro runs in the compiler; it and its dependencies are
            # not linked into the binary.
            behind_macro.add(key)
            macro_depth = depth
            continue
        reached.add(key)
    return reached, behind_macro


def classify():
    """(packages, members, where): the `cargo metadata` packages by
    (name, version), the workspace members, and for each other package
    {triple: class}."""
    meta = json.loads(run("cargo", "metadata", "--locked", "--format-version", "1"))
    packages = {(p["name"], p["version"]): p for p in meta["packages"]}
    members = {
        (p["name"], p["version"]) for p in meta["packages"] if p["source"] is None
    }
    where = collections.defaultdict(dict)
    for triple in TRIPLES:
        binary, behind = tree(triple, "normal", "-p", "lcm-cli")
        # Build-script dependencies and everything a proc-macro uses.
        with_build, _ = tree(triple, "normal,build", "--workspace")
        everything, _ = tree(triple, "normal,build,dev", "--workspace")
        for key in packages:
            if key in members:
                continue
            if key in binary:
                cls = "binary"
            elif key in with_build or key in behind:
                cls = "build"
            elif key in everything:
                cls = "dev"
            else:
                cls = "other"
            where[key][triple] = cls
    return packages, members, where


def license_files(package):
    """The names of the license files in the source of a crate."""
    source = pathlib.Path(package["manifest_path"]).parent
    return sorted(
        f.name for f in source.iterdir() if f.is_file() and LICENSE_FILE.match(f.name)
    )
