# ADR-078: `STACK_PATH_ESTIMATE`

Every value below is derived by hand from ADR-078, ADR-074 and ADR-075, not taken from a run.
The `.su` files are written by hand (`path:line:column:function<TAB>bytes<TAB>kind`); their
numbers are chosen, not a compiler's. The test is `crates/lcm-cli/tests/stack_path.rs`.

## `paths/`

The directory is the `--root`. Two profiles: `p` is `clang -c` of `a.c` and `b.c`; `q` adds
`lost.c`, which misses `absent.h` (the unit is partial). Both have `stack_usage` `su/`. The
evidence inputs are `p`: `a.su` 0, `b.su` 1; `q`: `a.su` 2, `b.su` 3.

| Function | Own frame | Calls | `p` | Inputs |
|---|---|---|---|---|
| `leaf` | 16 | none | **16** (its own frame) | 0 |
| `big` | 200 | none | **200** | 0 |
| `lonely` | 48 | none; nobody calls it (no node in the graph) | **48** | 0 |
| `mid` | 32 | `leaf` | 32 + 16 = **48** | 0 |
| `widest` | 24 | `mid` 48, `big` 200 | 24 + 200 = **224** (the most bytes, not the longest path, not the sum) | 0 |
| `util.h` `wrap` | 40 in both units | none | **40** | 0, 1 |
| `via_header` | 8 | `wrap` 40, `leaf` 16 | 8 + 40 = **48** | 0, 1 (`wrap`'s) |
| `b.c` `b_top` | 64 | `mid` 48 | 64 + 48 = **112** | 0 (`mid`, `leaf`), 1 (its own) |
| `lib_call` | 16 | `ext_put` external | `unknown/external_call_path` (rule 3, itself) | |
| `to_lib` | 16 | `lib_call` | `unknown/external_call_path` (rule 3, reached) | |
| `self_rec`, `to_rec` | 16 | `self_rec` | `unknown/recursive_call_path` (rule 2) | |
| `apply`, `to_apply` | 16 | through a pointer; `apply` | `unknown/indirect_call_path` (rule 2) | |
| `nosu` | no line | none | `not_available/missing_evidence` (rule 1) | |
| `to_nosu` | 16 | `nosu` | `not_available/missing_evidence` (rule 4) | |
| `vla` | `dynamic` | none | `unknown/unbounded_dynamic_stack` (rule 1) | |
| `to_vla` | 16 | `vla` | `unknown/unbounded_dynamic_stack` (rule 4) | |
| `util.h` `differ` | 8 and 12 | none | `unknown/translation_unit_dependent` (rule 1) | |
| `to_differ` | 16 | `differ` | `unknown/incomplete_stack_evidence` (rule 4) | |
| `all_three` | 16 | `differ`, `nosu`, `vla` | `unknown/unbounded_dynamic_stack` (the first of rule 4) | |
| `two_kinds` | 16 | `differ`, `nosu` | `not_available/missing_evidence` (the second of rule 4) | |
| `lib_and_vla` | 16 | `lib_call`, `vla` | `unknown/external_call_path` (rule 3 before 4) | |
| `rec_and_lib` | 16 | `self_rec`, `lib_call` | `unknown/recursive_call_path` (rule 2 before 3) | |
| `nosu_rec` | no line | itself | `not_available/missing_evidence` (rule 1 before 2) | |
| `lost.c` `lost` | not built in `p` | none | `not_available/missing_build_profile` (rule 1) | |

In `q` every function whose own frame is a number is `unknown/incomplete_call_graph` (rule 2:
`lost.c` is partial); the others keep rule 1's value (`nosu`, `nosu_rec`, `vla`, `differ`), and
`lost` is `not_available/missing_header`, its E being withheld.

`lcm report --group-by file` in `p`: the maximum of `b.c` is **112**, its only function's.

`--require-complete` with `p` alone: the values counted are `differ`'s
`STACK_ALLOCATION_ESTIMATE` and `STACK_PATH_ESTIMATE` (`translation_unit_dependent`) and
`to_differ`'s `STACK_PATH_ESTIMATE` (`incomplete_stack_evidence`): 3 `unknown`, 0 `not_available`,
in `util.h` and `a.c`. Everything else without a value is outside the required scope (ADR-006).

## `structural/`

One profile, `s.c`, `stack_usage` `su/`. `lib_call` is `external_call_path`, `self_rec`
`recursive_call_path`, `apply` `indirect_call_path`, `vla` and `to_vla`
`unbounded_dynamic_stack`: all decided by the program itself, so `--require-complete` succeeds and
the status is `complete` (ADR-006 supplement, #84).
