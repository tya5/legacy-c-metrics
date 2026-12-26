# CI example (ADR-045)

`base/` and `head/` are two commits of one small repository, source only; `lcm.toml` has the one
gate rule: `S_COMPLEXITY` of a function above 3 (ADR-004: 1 plus one for each `if`).

| Function | base | head | `lcm gate --base` |
|---|---|---|---|
| `old_fn` (`legacy.c`) | 5, a violation | 5 | `existing` (not a failure) |
| `new_fn` (`legacy.c`) | none | 5 | `new` (the failure, exit 30) |
| `small_fn` (`legacy.c`) | none | 2 | no violation |

`tests/ci/check-pr-gate-example.sh` builds the two commits and runs `examples/ci/lcm-pr-gate.sh`.
