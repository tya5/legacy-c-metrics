# ADR-046: the function call graph, `FAN_OUT` and `FAN_IN`

The directory is the `--root`. Two profiles: `p` is `clang -c a.c`, `clang -c b.c` and `clang -c c.c`;
`q` adds `clang -c lost.c`, which misses `absent.h` (the unit is partial and its E is
withheld). Every value below is derived by hand from ADR-046 and its supplement, not
taken from a run.

## Calls (the same in `p` and `q`)

An edge is (caller, callee node, count). Only evaluated calls count (the tree of
`E_COMPLEXITY`); macro expansions and statement expressions count like written code.

| Caller | Edges | Why |
|---|---|---|
| `calls` | `helper` ×2, `twice` ×1, `leaf` ×2, `dup` ×1, `ext` (external) ×1, indirect ×3 | `helper(x) + helper(x)`; `TWICE(x)` expands to `twice(x)` (the `static` of `util.h`, node (`util.h`, `twice`)); `(*leaf)(x)` names the function `leaf`, as does `leaf(y)` in the statement expression; `dup` binds to the definition in its own unit `a.c`, though `b.c` defines it too (ADR-046 supplement from the E26 question); `ext` has none; `fp(x)`, `(*fp)(x)`, `s.cb(x)` go through pointers; `__builtin_expect` is no edge |
| `chosen` | `leaf` ×1 | `__builtin_choose_expr` is an unsupported expression (E `unresolved_effective_structure`), but its selected child `leaf(x)` is walked; `helper(x)` is not selected, so not evaluated |
| `made` | `leaf` ×1 | `MAKE(made)` defines it (an `effective_only` record per profile) |
| `other` | `twice` ×1, `leaf` ×1, `dup` ×1, `made` ×1 | `dup` is `b.c`'s own definition; `made` is one external-linkage definition, the record of `a.c` |
| `third` | `dup` (ambiguous) ×1 | `c.c` only declares `dup`, and the profile has two definitions (`a.c`, `b.c`) |
| `helper`, `dup`, `leaf`, `twice`, `spare` | none | |

## Values

`FAN_OUT` = distinct function, external and ambiguous nodes; its availability is
`E_COMPLEXITY`'s. `FAN_IN` = call sites from `function` edges, unless (1) E is
`not_applicable` / `missing_build_profile` / `unmatched_function`, (2) the name is
ambiguous and some function calls that name (an `ambiguous` edge), (3) the caller side is incomplete: any unit of the profile for external
linkage, the units that read its file for `static`.

| Function | `FAN_OUT` p | `FAN_IN` p | `FAN_OUT` q | `FAN_IN` q | Why `FAN_IN` |
|---|---|---|---|---|---|
| `a.c` `helper` | 0 | **2** | 0 | **2** | `static`; only `a.c` reads it, and `a.c` is complete in `q` too |
| `a.c` `dup`, `b.c` `dup` | 0 | `ambiguous_call_target` | 0 | `ambiguous_call_target` | `third` calls the duplicate name from a unit without a definition (an `ambiguous` edge); (2) comes before (3) |
| `a.c` `spare`, `b.c` `spare` | 0 | **0** | 0 | `incomplete_call_graph` | a duplicate name nobody calls: no `ambiguous` edge, so each definition's `FAN_IN` is 0 (ADR-046 supplement from the E26 review); in `q` (3) applies |
| `a.c` `leaf` | 0 | **5** | 0 | `incomplete_call_graph` | `calls` 2, `chosen` 1, `made` 1, `other` 1; in `q` `lost.c` is partial |
| `a.c` `calls` | **5** | 0 | **5** | `incomplete_call_graph` | `helper`, `twice`, `leaf`, `dup`, `ext` |
| `a.c` `chosen` | `unresolved_effective_structure` | 0 | same | `incomplete_call_graph` | its E is unknown, so `FAN_OUT` is |
| `a.c` `made` | **1** | **1** | **1** | `incomplete_call_graph` | called by `other` |
| `b.c` `other` | **4** | 0 | **4** | `incomplete_call_graph` | `twice`, `leaf`, `dup`, `made` |
| `c.c` `third` | **1** | 0 | **1** | `incomplete_call_graph` | the `ambiguous` node `dup` |
| `lost.c` `lost` | `missing_build_profile` | `missing_build_profile` | `missing_header` | `incomplete_call_graph` | (1) in `p`: not built; in `q` its unit is partial: the reason is the graph's, not the unit's |
| `util.h` `twice` | 0 | **2** | `missing_header` | `incomplete_call_graph` | `static` in a header: `calls` 1 + `other` 1, summed across `a.c` and `b.c`; in `q` `lost.c` also reads `util.h` and is partial |

## `lcm report --group-by file`

A file's row aggregates its functions' values (function distribution): unavailable when
any is (the first reason), `not_applicable` when none is in the target set.
`FAN_OUT`: `a.c` `unresolved_effective_structure` (`chosen`) in both; `b.c` 4; `c.c` 1; `lost.c`
`not_applicable` in `p`, `missing_header` in `q`; `util.h` 0 in `p`, `missing_header` in `q`.
`FAN_IN`: `a.c` and `b.c` `ambiguous_call_target` (`dup`) in both; `c.c` 0 in `p`,
`incomplete_call_graph` in `q`; `lost.c`
`not_applicable` in `p`, `incomplete_call_graph` in `q`; `util.h` 2 in `p`,
`incomplete_call_graph` in `q`.
