#!/usr/bin/env bash
# Run examples/ci/lcm-pr-gate.sh (ADR-045) with the built `lcm` on a small git
# repository: the base commit has one existing violation, the head commit keeps it
# and adds a new one. The gate must exit 30 and the SARIF must fail for the new
# violation only (the existing one is `unchanged`, level `note`).
#
# usage: tests/ci/check-pr-gate-example.sh LCM_BINARY   (from the repository root)
set -euo pipefail

repo=$PWD
lcm=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
fixture=$repo/tests/fixtures/c/ci-example
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

export GIT_AUTHOR_NAME=ci GIT_AUTHOR_EMAIL=ci@example.invalid
export GIT_COMMITTER_NAME=ci GIT_COMMITTER_EMAIL=ci@example.invalid

project=$work/project
mkdir "$project"
cd "$project"
git init -q .
cp "$fixture"/base/*.c .
git add . && git commit -q -m base
base=$(git rev-parse HEAD)
cp "$fixture"/head/*.c .
git add . && git commit -q -m head
head=$(git rev-parse HEAD)

check_sarif() {
  # `python3` is `python` on some hosts; a native Python needs a native path.
  local py dir=$1 findings=$2
  py=$(command -v python3 || command -v python)
  dir=$(cygpath -m "$dir" 2>/dev/null || echo "$dir")
  "$py" -I - "$dir" "$findings" <<'PY'
import json, sys

directory, findings = sys.argv[1], sys.argv[2]
log = json.load(open(directory + "/gate.sarif", encoding="utf-8"))
results = log["runs"][0]["results"]
failing = [r for r in results if r["level"] == "error"]
kept = [r for r in results if r["level"] != "error"]
text = lambda r: r["message"]["text"]
assert len(failing) == 1 and "new_fn" in text(failing[0]), failing
assert failing[0]["baselineState"] == "new", failing
assert len(kept) == 1 and "old_fn" in text(kept[0]), kept
assert kept[0]["baselineState"] == "unchanged", kept
assert log["runs"][0]["invocations"][0]["exitCode"] == 30

# Findings exist for a build profile only; the source-only run examined no file.
log = json.load(open(directory + "/findings.sarif", encoding="utf-8"))
results = log["runs"][0]["results"]
line = lambda r: r["locations"][0]["physicalLocation"]["region"]["startLine"]
if findings == "none":
    assert results == [], results
    assert log["runs"][0]["invocations"][0]["exitCode"] == 0
else:
    results.sort(key=line)
    assert [line(r) for r in results] == [6, 17], results
    assert [r["level"] for r in results] == ["warning", "error"], results
    assert [r["baselineState"] for r in results] == ["unchanged", "new"], results
    assert all(r["ruleId"] == "lcm/banned-api" for r in results), results
    assert log["runs"][0]["invocations"][0]["exitCode"] == 30
PY
}

# run_gate NAME COMPILE_COMMANDS [CACHE_DIR]: the script with the cache in CACHE_DIR, if given.
run_gate() {
  local name=$1 compile_commands=$2 cache=${3:-} status=0 findings=found
  test -n "$compile_commands" || findings=none
  LCM_CACHE_DIR=$cache LCM=$lcm sh "$repo/examples/ci/lcm-pr-gate.sh" "$base" "$head" "$compile_commands" \
    "$fixture/lcm.toml" "$work/$name.sqlite" "$work/$name.sarif" || status=$?
  test "$status" -eq 30 || { echo "$name: expected exit 30, got $status" >&2; exit 1; }
  check_sarif "$work/$name.sarif" "$findings"
  test "$(git rev-parse HEAD)" = "$head" || { echo "$name: the checkout was not restored" >&2; exit 1; }
  echo "$name: exit 30, only new_fn fails ($findings findings)"
}

# The number of entries of the cache in $1.
cache_entries() {
  "$lcm" cache info --cache-dir "$1" | grep -oE '"entries": *[0-9]+' | grep -oE '[0-9]+'
}

# A run that finds everything in the cache stores nothing new (ADR-056: the head
# analysis and the next run reuse the translation units that did not change).
check_cache_reuse() {
  local name=$1 compile_commands=$2 cache=$work/cache-$1 before
  run_gate "$name-cached" "$compile_commands" "$cache"
  before=$(cache_entries "$cache")
  test "$before" -gt 0 || { echo "$name: the cache is empty" >&2; exit 1; }
  run_gate "$name-cached-again" "$compile_commands" "$cache"
  test "$(cache_entries "$cache")" = "$before" || { echo "$name: the second run stored new results" >&2; exit 1; }
  echo "$name: $before cache entries, none added by the second run"
}

# Source only.
run_gate source-only ""
check_cache_reuse source-only ""

# With a build profile: a compilation database of the tree (absolute paths, so
# not on Windows, where the shell and the compiler spell paths differently).
case "$(uname -s)" in
  MINGW* | MSYS* | CYGWIN*) echo "compile_commands run skipped on Windows" ;;
  *)
    {
      echo "["
      # The database of the head build: it has an entry for the file the head adds.
      printf '{"directory": "%s", "file": "%s", "arguments": ["cc", "-c", "%s"]},\n' \
        "$project" "$project/legacy.c" "$project/legacy.c"
      printf '{"directory": "%s", "file": "%s", "arguments": ["cc", "-c", "%s"]}\n' \
        "$project" "$project/added.c" "$project/added.c"
      echo "]"
    } > "$work/compile_commands.json"
    run_gate with-profile "$work/compile_commands.json"
    check_cache_reuse with-profile "$work/compile_commands.json"
    ;;
esac

# A gate error (here: a configuration that is not there) leaves no SARIF file, and the
# error envelope is on stderr.
status=0
LCM=$lcm sh "$repo/examples/ci/lcm-pr-gate.sh" "$base" "$head" "" \
  "$work/no-such.toml" "$work/error.sqlite" "$work/error.sarif" 2> "$work/error.stderr" || status=$?
test "$status" -eq 10 || { echo "error: expected exit 10, got $status" >&2; exit 1; }
test ! -e "$work/error.sarif/gate.sarif" || { echo "error: a SARIF file was left" >&2; exit 1; }
grep -q '"status": "error"' "$work/error.stderr" || { echo "error: no envelope on stderr" >&2; exit 1; }
echo "error: exit 10, envelope on stderr, no SARIF file"
