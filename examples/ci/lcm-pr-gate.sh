#!/bin/sh
# Fail a pull request (merge request) only for the violations it adds (ADR-045).
#
# usage: lcm-pr-gate.sh BASE HEAD COMPILE_COMMANDS CONFIG DB SARIF
#
#   BASE, HEAD        the commits to compare (anything `git rev-parse` accepts)
#   COMPILE_COMMANDS  the compile_commands.json of the build (the head's: it may list
#                     files the base does not have), or "" for source only. It gives
#                     the build profile only; the files analyzed are always the
#                     tracked *.c files of the checked-out commit.
#   CONFIG            the lcm.toml with the [[gate.rules]] (and [[gate.exceptions]])
#   DB                the SQLite file both analyses are stored in (created)
#   SARIF             where the SARIF log of `lcm gate` is written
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
# The exit code is the one of `lcm gate` (0: no new or worsened violation, 30: some).
# Any other exit code (10/32/40, or an `lcm analyze` error) comes with the error
# envelope on stderr and no SARIF file. The snapshot IDs are read
# from the envelope of each `lcm analyze` (`result.snapshot_id`; a pretty-printed
# envelope is fine).
set -eu

if [ "$#" -ne 6 ]; then
  echo "usage: $0 BASE HEAD COMPILE_COMMANDS CONFIG DB SARIF" >&2
  exit 2
fi
base=$1
head=$2
compile_commands=$3
config=$4
db=$5
sarif=$6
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
  set -- --source-list "$work/sources.txt"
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

code=0
"$lcm" gate --db "$db" --config "$config" --snapshot "$head_id" --base "$base_id" \
  --format sarif > "$work/gate.out" || code=$?
rm -f "$sarif"
case "$code" in
  0 | 30) mv "$work/gate.out" "$sarif" ;;
  *) cat "$work/gate.out" >&2 ;;
esac
exit "$code"
