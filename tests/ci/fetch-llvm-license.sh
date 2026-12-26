#!/usr/bin/env bash
# Fetch the LICENSE.TXT of the LLVM source the release is built from
# (tests/ci/build-release-llvm.sh builds the llvm-project 18.1.8 source), for
# THIRD_PARTY_LICENSES (ADR-042). The file is the one of the release tag of the
# llvm.org repository; its SHA-256 is checked.
#
# usage: tests/ci/fetch-llvm-license.sh OUTPUT_FILE
set -euo pipefail

version=18.1.8
sha256=8d85c1057d742e597985c7d4e6320b015a9139385cff4cbae06ffc0ebe89afee
out=$1

curl -fsSL -o "$out" \
  "https://raw.githubusercontent.com/llvm/llvm-project/llvmorg-$version/llvm/LICENSE.TXT"
actual=$(shasum -a 256 "$out" | cut -d' ' -f1)
if [ "$actual" != "$sha256" ]; then
  echo "LICENSE.TXT of LLVM $version: sha256 $actual, expected $sha256" >&2
  exit 1
fi
