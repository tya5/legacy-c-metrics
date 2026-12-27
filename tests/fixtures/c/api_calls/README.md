# ADR-067: `HEAP_API_COUNT` and `BLOCKING_CALL_COUNT`

The directory is the `--root`. Two profiles: `p` is `clang -c a.c`, `b.c` and `c.c`; `q` is `a.c` and
`c.c` (`b.c` has no entry: its function's E is `missing_build_profile`). Every value below is derived
by hand from ADR-067 and ADR-046, not taken from a run.

A function's value is the sum of the counts of its call edges (ADR-046: `function`, `external` and
`ambiguous` edges, by the callee's Clang name; `indirect` edges are never counted) whose name is in
the list. The calls come from the expanded tree, so a macro counts by the name it expands to.
The availability is `FAN_OUT`'s (the function's `E_COMPLEXITY`), except that without a
`blocking_apis` key `BLOCKING_CALL_COUNT` is `not_available/missing_api_list` where it would be a number.

## Lists

* heap: `malloc`, `calloc`, `realloc`, `free`, `aligned_alloc`, plus `heap_apis`.
* blocking: only `blocking_apis` (no default; an empty array is a list that counts 0).

Three configurations are run: (A) no `lcm.toml`; (B) `heap_apis = ["pool_get", "pool_put"]` and
`blocking_apis = []`; (C) `blocking_apis = ["os_delay", "os_wait"]` only.

## Calls (the same in `p` and `q`)

| Function | Calls | Why |
|---|---|---|
| `pool_get` | `malloc` x1 | the project defines `pool_get`, which the other functions call |
| `standard` | `malloc`, `calloc`, `realloc`, `aligned_alloc` x1 each, `free` x2 | the five standard names (`free(a)`, `free(b)`) |
| `configured` | `pool_get` x2 (a `function` edge), `pool_put` x2 (`external`), `free` x1, `malloc` x1 | `free(malloc(n))` |
| `via_macro` | `malloc` x1, `free` x1 | `xmalloc(n)` expands to `malloc(n)`, `release(p)` to `free(p)` |
| `via_pointer` | `indirect` x2 | `malloc` as a value is no call; `f(n)` and `m(n)` go through pointers |
| `project_named` | `pool_get` x1 (a `function` edge) | counts by the name even though the project defines it |
| `waits` | `os_delay` x2, `os_wait` x1, `other` x1 | |
| `only_p` (`b.c`) | `os_delay` x1 | only in `p` |
| `chosen` (`c.c`) | `os_wait` x1 | `__builtin_choose_expr` is an unsupported expression (E `unresolved_effective_structure`) |

## Values (`HEAP_API_COUNT` | `BLOCKING_CALL_COUNT`)

| Function | A: p, q | B: p, q | C: p, q | Why |
|---|---|---|---|---|
| `pool_get` | 1 \| `missing_api_list` | 1 \| 0 | 1 \| 0 | `malloc` |
| `standard` | 6 \| `missing_api_list` | 6 \| 0 | 6 \| 0 | 1+1+1+1+2 |
| `configured` | 2 \| `missing_api_list` | 6 \| 0 | 2 \| 0 | A, C: `free`+`malloc`; B: plus `pool_get` x2 and `pool_put` x2 |
| `via_macro` | 2 \| `missing_api_list` | 2 \| 0 | 2 \| 0 | |
| `via_pointer` | 0 \| `missing_api_list` | 0 \| 0 | 0 \| 0 | pointers are not counted |
| `project_named` | 0 \| `missing_api_list` | 1 \| 0 | 0 \| 0 | B counts the project's own `pool_get` |
| `waits` | 0 \| `missing_api_list` | 0 \| 0 | 0 \| 3 | C: `os_delay` x2 + `os_wait` x1 |
| `only_p` in `p` | 0 \| `missing_api_list` | 0 \| 0 | 0 \| 1 | |
| `only_p` in `q` | `missing_build_profile` for both, in A, B and C | | | its E is `missing_build_profile` (the contract that a file with no entry in a profile has that reason for every per-profile value) |
| `chosen` | `unresolved_effective_structure` for both, in A, B and C | | | its E is unknown, so the availability is E's |

## `lcm report --group-by file` (configuration C)

A file's row aggregates its functions' values: the sum, or the first unavailable reason, or `not_applicable`
when none of its functions is in the target set. Checked rows: `a.c` in `p`: `HEAP_API_COUNT` 11 (1+6+2+2+0+0+0, the same in B except `configured` and `project_named`) and
`BLOCKING_CALL_COUNT` 3 (`waits`); `b.c` in `p`: `HEAP_API_COUNT` 0 and
`BLOCKING_CALL_COUNT` 1; `b.c` in `q`: `not_applicable` for both (its only function is
`missing_build_profile`); `c.c` in `p`: `unresolved_effective_structure` for both (`chosen`).

## `--require-complete` (ADR-067 supplement)

`missing_api_list` is outside the required scope, like `missing_build_profile`: the value is output with its
reason but is not counted as incomplete. `b.c` alone in profile `p`, with `--require-complete`: no `lcm.toml`
-> status `complete`, exit 0, `only_p` has `HEAP_API_COUNT` 0 and `BLOCKING_CALL_COUNT` `missing_api_list`;
with `blocking_apis = ["os_delay"]` -> `complete` and `BLOCKING_CALL_COUNT` 1.

## `invalid_config`

Names that are not C identifiers (`9lives`, `os-delay`, an empty string), a non-array value, an
unknown key under `[embedded]` and a non-table `embedded` are `invalid_config` with the key
(`embedded.heap_apis[1]`, ...); they are in the cases of `config_command.rs`.
