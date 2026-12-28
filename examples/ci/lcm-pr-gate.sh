#!/bin/sh
# Fail a pull request (merge request) only for the violations and findings it adds
# (ADR-045, ADR-070).
#
# usage: lcm-pr-gate.sh BASE HEAD COMPILE_COMMANDS CONFIG DB SARIF_DIR
#
#   BASE, HEAD        the commits to compare (anything `git rev-parse` accepts)
#   COMPILE_COMMANDS  the compile_commands.json of the build (the head's: it may list
#                     files the base does not have), or "" for source only. It gives
#                     the build profile only; the files analyzed are always the
#                     tracked *.c files of the checked-out commit.
#   CONFIG            the lcm.toml with the [[gate.rules]] (and [[gate.exceptions]]) and
#                     the [rules] of the findings (`banned_apis`, `fail_on`); both
#                     analyses and both checks read it
#   DB                the SQLite file both analyses are stored in (created)
#   SARIF_DIR         the directory (created) where `gate.sarif`, the SARIF log of
#                     `lcm gate`, and `findings.sarif`, the one of `lcm findings`, are
#                     written
#
# With LCM_CACHE_DIR set, both analyses use that directory as the translation-unit
# cache (`--cache-dir`, ADR-056): the head analysis reuses what the base analysis
# stored for the translation units the head does not change, and a CI cache that
# saves and restores the directory (see github-actions.yml) carries it from run to
# run. The cache key holds the absolute path of the checkout, so give every run the
# same one. Without it `lcm` uses its default cache directory.
#
# Run it at the root of the git checkout, with `lcm` on PATH (or in $LCM). BASE and
# HEAD are checked out in turn (detached) and the checkout is put back at the end;
# the working tree must be clean. Build the project first, once, for the compile
# commands.
#
# The exit code is 30 when `lcm gate` (a new or worsened violation) or `lcm findings
# --base` (a new finding of a rule in `fail_on`) exits 30, else 0. Any other exit code
# (10/32/40, or an `lcm analyze` error) comes with the error envelope on stderr and no
# SARIF file of the command that failed. The snapshot IDs are read from the envelope of
# each `lcm analyze` (`result.snapshot_id`; a pretty-printed envelope is fine).
set -eu

if [ "$#" -ne 6 ]; then
  echo "usage: $0 BASE HEAD COMPILE_COMMANDS CONFIG DB SARIF_DIR" >&2
  exit 2
fi
base=$1
head=$2
compile_commands=$3
config=$4
db=$5
sarif_dir=$6
lcm=${LCM:-lcm}

work=$(mktemp -d)
original=$(git symbolic-ref --quiet --short HEAD || git rev-parse HEAD)
restore() {
  git checkout --quiet "$original"
  rm -rf "$work"
}
trap restore EXIT

# Analyze the checked-out commit into $db; its snapshot ID is left in $snapshot_id.
# An error envelope of `lcm analyze` is shown on stderr, and its exit code is ours.
analyze() {
  git ls-files -- '*.c' > "$work/sources.txt"
  set -- --source-list "$work/sources.txt" --config "$config"
  if [ -n "$compile_commands" ]; then
    set -- "$@" --compile-commands "$compile_commands"
  fi
  if [ -n "${LCM_CACHE_DIR:-}" ]; then
    set -- "$@" --cache-dir "$LCM_CACHE_DIR"
  fi
  code=0
  "$lcm" analyze --root . "$@" --db "$db" > "$work/envelope.json" || code=$?
  if [ "$code" -ne 0 ]; then
    cat "$work/envelope.json" >&2
    exit "$code"
  fi
  # `snapshot_id` is a key of `result` only, once in the envelope.
  snapshot_id=$(grep -oE '"snapshot_id": *[0-9]+' "$work/envelope.json" | grep -oE '[0-9]+') || {
    echo "lcm analyze printed no snapshot_id" >&2
    exit 2
  }
}

git checkout --quiet --detach "$base"
analyze
base_id=$snapshot_id
git checkout --quiet --detach "$head"
analyze
head_id=$snapshot_id

# Both checks run. Each writes its SARIF file when it ran (exit 0 or 30), and shows its
# error envelope on stderr otherwise; the exit code is the first other than 0 and 30, else
# 30 if either is 30.
gate_code=0
"$lcm" gate --db "$db" --config "$config" --snapshot "$head_id" --base "$base_id" \
  --format sarif > "$work/gate.out" || gate_code=$?
findings_code=0
"$lcm" findings --db "$db" --config "$config" --snapshot "$head_id" --base "$base_id" \
  --format sarif > "$work/findings.out" || findings_code=$?
mkdir -p "$sarif_dir"
code=0
for name in gate findings; do
  rm -f "$sarif_dir/$name.sarif"
done
for check in "gate $gate_code" "findings $findings_code"; do
  set -- $check
  case "$2" in
    0) mv "$work/$1.out" "$sarif_dir/$1.sarif" ;;
    30)
      mv "$work/$1.out" "$sarif_dir/$1.sarif"
      if [ "$code" -eq 0 ]; then code=30; fi
      ;;
    *)
      cat "$work/$1.out" >&2
      if [ "$code" -eq 0 ] || [ "$code" -eq 30 ]; then code=$2; fi
      ;;
  esac
done
exit "$code"
