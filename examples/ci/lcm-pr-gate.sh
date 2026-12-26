#!/bin/sh
# Fail a pull request (merge request) only for the violations it adds (ADR-045).
#
# usage: lcm-pr-gate.sh BASE HEAD COMPILE_COMMANDS CONFIG DB SARIF
#
#   BASE, HEAD        the commits to compare (anything `git rev-parse` accepts)
#   COMPILE_COMMANDS  the compile_commands.json of the build, or "" for source only
#                     (every tracked *.c file, no build profile)
#   CONFIG            the lcm.toml with the [[gate.rules]] (and [[gate.exceptions]])
#   DB                the SQLite file both analyses are stored in (created)
#   SARIF             where the SARIF log of `lcm gate` is written
#
# Run it at the root of the git checkout, with `lcm` on PATH (or in $LCM). BASE and
# HEAD are checked out in turn (detached) and the checkout is put back at the end;
# the working tree must be clean. A compile_commands.json must describe the files of
# the tree, so it is used for both commits (build the project first, once).
#
# The exit code is the one of `lcm gate` (0: no new or worsened violation, 30: some,
# 10/32/40: an error, the error envelope is then in SARIF). The snapshot IDs are read
# from the envelope of each `lcm analyze` (`result.snapshot_id`).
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

# Analyze the checked-out commit into $db and print its snapshot ID.
analyze() {
  if [ -n "$compile_commands" ]; then
    "$lcm" analyze --root . --compile-commands "$compile_commands" --db "$db" > "$work/envelope.json"
  else
    git ls-files -- '*.c' > "$work/sources.txt"
    "$lcm" analyze --root . --source-list "$work/sources.txt" --db "$db" > "$work/envelope.json"
  fi
  sed -n 's/.*"snapshot_id":\([0-9][0-9]*\).*/\1/p' "$work/envelope.json"
}

git checkout --quiet --detach "$base"
base_id=$(analyze)
git checkout --quiet --detach "$head"
head_id=$(analyze)
if [ -z "$base_id" ] || [ -z "$head_id" ]; then
  echo "lcm analyze printed no snapshot_id" >&2
  exit 2
fi

status=0
"$lcm" gate --db "$db" --config "$config" --snapshot "$head_id" --base "$base_id" \
  --format sarif > "$sarif" || status=$?
exit "$status"
