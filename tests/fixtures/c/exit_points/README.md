# EXIT_POINT_COUNT fixture (ADR-061)

Hand derivation of `tests/fixtures/c/exit_points/`, owned by
`crates/lcm-cli/tests/exit_point_count.rs`. The metric exists only in E (per build profile). Its
value is the sum of: the `return` statements of the expanded AST (also those from macros, also
unreachable ones); the calls whose callee is declared or typed `noreturn` (also unreachable ones;
not inside `sizeof` or an unselected `_Generic` association; the walk never enters a type, so a `typeof` operand is not visited either: E_COMPLEXITY of a function that declares a local with `typeof(expression)` is `unresolved_effective_structure`, so no fixture function can show it); and 1 when some path
reachable from the entry reaches the end of the body (a predecessor of the CFG's exit block that is
reachable and neither returns nor ends in a call that does not return). `break`, `continue` and
`goto` are not counted. No system header is included: `exit`, `abort` and `longjmp` are declared
plainly and Clang knows them as builtins that do not return.

## `k.c` (profile `p` as it is, profile `q` with `-DQ`)

| function | p | q | derivation |
|---|---|---|---|
| fatal | 1 | 1 | `exit(1)`; the body does not fall off. |
| die | 1 | 1 | `abort()`; the declaration carries `__attribute__((noreturn))`. |
| multi | 3 | 3 | three `return`s, the last statement returns. |
| falls | 1 | 1 | no return; `if (a) ordinary();` can reach the end: 1. |
| early | 2 | 2 | one `return`, and the fall off the end: 1 + 1. |
| halts | 1 | 1 | `exit(1)` ends the only path: 1. |
| aborts | 2 | 2 | `abort()` and `exit(0)`: 2; no path falls off. |
| jumps | 1 | 1 | `longjmp`: 1. |
| own | 2 | 2 | `fatal()` (`_Noreturn`) and `die()` (attribute): 2. |
| through_pointer | 1 | 1 | `stop()` is called through a pointer whose type is `noreturn`; `hook()` is not. |
| forever | 0 | 0 | `while (1)` never ends: no return, no fall off. |
| leaves_loop | 1 | 1 | `break` is not counted; the loop is left and the body ends: 1. |
| all_arms | 3 | 3 | every arm of the `switch` returns, a `default` exists: 3 returns, no fall off. |
| missing_default | 3 | 3 | two returns; no `default`, so the end is reachable: 2 + 1. |
| in_macro | 4 | 4 | `CHECK` twice expands a `return` each, plus `return 0`: 3; `DIE()` expands `fatal()`: 1. |
| in_sizeof | 1 | 1 | the `return`: 1. `never()` in `sizeof` is not evaluated. |
| in_generic | 1 | 1 | the `return`: 1. `never()` in the arm `_Generic` does not select is not evaluated. |
| dead_calls | 2 | 2 | `return;` and the unreachable `fatal()`: 2; nothing reaches the end. |
| dead_flow | 1 | 1 | the `return;`; `ordinary();` after it is unreachable, so it does not make a fall off the end. |
| moves | 1 | 1 | `break`, `continue`, `goto` are not counted; one `return`. |
| server | 1 | 1 | `for (;;)` left only by its `return`. |
| empty | 1 | 1 | an empty body falls off the end. |
| shape | 2 | 3 | `p`: `return 1`, `return 2`. `q`: `return 1`, `abort()`, `fatal()`; no fall off. |
| tail | 1 | 2 | `p`: the end is reachable: 1. `q`: `exit(1)` is a call and `a == 0` still falls off: 1 + 1. |

## `headers/` (profile `p`: `tu_a.c` with `-DLIMIT=1`, `tu_b.c` as it is)

| function | value | derivation |
|---|---|---|
| `shared.h` `clamp` | `translation_unit_dependent` | two returns in `tu_a.c`, one in `tu_b.c`. |
| `shared.h` `same` | 1 | one `return` in both units. |
| `tu_a.c` `a_only`, `tu_b.c` `b_only` | 1, 1 | one `return` each. |
