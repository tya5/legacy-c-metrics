# CI example (ADR-045)

`base/` and `head/` are two commits of one small repository, source only; `lcm.toml` has the one
gate rule: `S_COMPLEXITY` of a function above 3 (ADR-004: 1 plus one for each `if`), and the
findings rule: a call of `gets` (`banned_apis`), which fails when it is new (`fail_on`).

| Function | base | head | `lcm gate --base` |
|---|---|---|---|
| `old_fn` (`legacy.c`) | 5, a violation | 5 | `existing` (not a failure) |
| `new_fn` (`legacy.c`) | none | 5 | `new` (the failure, exit 30) |
| `small_fn` (`legacy.c`) | none | 2 | no violation |
| `added_fn` (`added.c`) | the file does not exist | 1 | no violation |

Findings (`lcm findings --base`): `old_fn` and `new_fn` each call `gets` once. The call in `old_fn` is
in both commits, so it is `existing` (line 6 of `legacy.c`); the call in `new_fn` (line 17 of the head)
is `new`, and fails. Findings are only found for a build profile: in the source-only run no file is
examined and `findings.sarif` has no result.

`added.c` is a file the PR adds: the compilation database of the head build has an entry for it, and the
base analysis must still succeed with that database (the files analyzed are the tracked ones of each commit).

`tests/ci/check-pr-gate-example.sh` builds the two commits and runs `examples/ci/lcm-pr-gate.sh`.
