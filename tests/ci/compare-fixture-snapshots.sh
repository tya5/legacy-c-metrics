#!/usr/bin/env bash
# Compare the fixture envelopes of the CI hosts byte for byte: every host's
# envelope must equal the first one. No stored copy is involved (testing.md §6):
# the hosts are compared with each other.
#
# usage: tests/ci/compare-fixture-snapshots.sh DOWNLOAD_DIR EXPECTED_HOST_COUNT
set -euo pipefail

dir=$1
expected=$2
envelopes=("$dir"/*/envelope.json)
if [ "${#envelopes[@]}" -ne "$expected" ]; then
  echo "expected $expected host envelopes in $dir, found ${#envelopes[@]}" >&2
  exit 1
fi
status=0
for envelope in "${envelopes[@]}"; do
  if cmp "${envelopes[0]}" "$envelope"; then
    echo "same as $(basename "$(dirname "${envelopes[0]}")"): $envelope ($(wc -c < "$envelope") bytes)"
  else
    echo "DIFFERENT from $(basename "$(dirname "${envelopes[0]}")"): $envelope" >&2
    status=1
  fi
done
exit $status
