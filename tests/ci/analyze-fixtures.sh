#!/usr/bin/env bash
# Analyze every S/P fixture source-only with the built `lcm` and keep the stdout
# envelope for tests/ci/compare-fixture-snapshots.sh (M2: the S/P results of the
# same input fixtures agree across operating systems, testing.md §6).
#
# usage: tests/ci/analyze-fixtures.sh LCM_BINARY OUTPUT_DIR   (from the repository root)
#
# Paths are relative so that the same command line works on every host. The list
# is sorted by byte value, so the order of the envelope does not depend on the
# host's directory listing order.
set -euo pipefail

lcm=$1
out=$2
mkdir -p "$out"
git ls-files -- ':(glob)tests/fixtures/c/**/*.c' ':(glob)tests/fixtures/c/**/*.h' \
  | sed 's|^tests/fixtures/c/||' \
  | LC_ALL=C sort > "$out/list.txt"
test -s "$out/list.txt"
"$lcm" analyze --no-cache --root tests/fixtures/c --source-list "$out/list.txt" > "$out/envelope.json"
