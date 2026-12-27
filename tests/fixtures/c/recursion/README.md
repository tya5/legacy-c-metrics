# ADR-066: `RECURSIVE_CALL_COUNT`

The directory is the `--root`. Two profiles: `p` is `clang -c a.c`, `clang -c b.c` and
`clang -c c.c`; `q` adds `clang -c lost.c`, which misses `absent.h` (the unit is partial and its
E is withheld). Every value below is derived by hand from ADR-066 and ADR-046, not taken from a
run.

## The graph (the same in `p` and `q`)

Nodes are the analyzed functions, edges the `function` edges with their counts (external and
indirect edges are not in the graph). A function's value is the sum of the counts of its edges
to functions of its own strongly connected component, itself included.

| Function | `function` edges | Component | Value |
|---|---|---|---|
| `direct` | `direct` x2 | itself (two self calls) | **2** |
| `ping` | `pong` x1 | `ping`, `pong`, `pung` | **1** |
| `pong` | `pung` x1 | the same | **1** |
| `pung` | `ping` x1, `leaf` x1 | the same | **1** (the call to `leaf` leaves the component) |
| `leaf` | none | itself, no cycle | **0** |
| `entry` | `ping`, `direct` (`ext` is external) | itself, no cycle | **0** (it calls into cycles, is not in one) |
| `countdown` (`static`) | `countdown` x1 | itself | **1** |
| `use_countdown` | `countdown` x1 | itself, no cycle | **0** |
| `via_pointer` | none (`fp(n)` is indirect) | itself | **0** |
| `apply` | `via_pointer` x1 (`apply` as an argument is no call) | itself, no cycle | **0** |
| `fp_rec` | none (`f(n - 1)` is indirect) | itself | **0** (recursion through a pointer is not counted) |
| `chosen` | `chosen` x1 (the selected child of `__builtin_choose_expr`) | itself | its `E_COMPLEXITY` is `unresolved_effective_structure` |
| `amb` of `a.c` | `loop_c` x1 | none unless `amb` is read as both definitions | see below |
| `amb` of `b.c`, `twin` of `a.c` and `b.c` | none | itself | **0** |
| `loop_c` | `amb` (ambiguous: two definitions, `a.c` and `b.c`) | none as written | see below |
| `solo_c` | `twin` (ambiguous: `a.c` and `b.c`) | none as written | see below |
| `lost` | none (its unit is withheld) | | its `E_COMPLEXITY` is unavailable (rule 1 below) |

## Availability (ADR-066 order)

1. The function's `E_COMPLEXITY` unavailable: the same availability and reason.
2. Any unit of the profile is partial: `unknown` / `incomplete_call_graph`.
3. Otherwise `ambiguous` edges are added as edges to all definitions of the name and the value
   is recomputed; if it changes, `unknown` / `ambiguous_call_target`, else available.

Rule 3: with the `ambiguous` edge `loop_c -> amb` read as edges to both definitions,
`loop_c -> amb(a.c) -> loop_c` is a cycle, so `loop_c` and `amb` of `a.c` change from 0 to 1.
`amb` of `b.c` stays 0 (it has no edge to `loop_c`) and is available. The `ambiguous` edge
`solo_c -> twin` reaches definitions that call nothing: no cycle can form, `solo_c` stays 0 and
is available.

| Function | `p` | `q` | Why |
|---|---|---|---|
| `a.c` `leaf` | 0 | `incomplete_call_graph` | in `q` `lost.c` is partial |
| `a.c` `direct` | 2 | `incomplete_call_graph` | |
| `a.c` `ping`, `pong`, `pung` | 1, 1, 1 | `incomplete_call_graph` | |
| `a.c` `entry` | 0 | `incomplete_call_graph` | |
| `a.c` `countdown` | 1 | `incomplete_call_graph` | a `static` function too: the rule is the profile's, not the file's |
| `a.c` `use_countdown` | 0 | `incomplete_call_graph` | |
| `a.c` `via_pointer`, `apply`, `fp_rec` | 0, 0, 0 | `incomplete_call_graph` | |
| `a.c` `chosen` | `unresolved_effective_structure` | `unresolved_effective_structure` | rule 1 comes first |
| `a.c` `amb` | `ambiguous_call_target` | `incomplete_call_graph` | rule 2 comes before rule 3 |
| `a.c` `twin`, `b.c` `twin` | 0, 0 | `incomplete_call_graph` | |
| `b.c` `amb` | 0 | `incomplete_call_graph` | |
| `c.c` `loop_c` | `ambiguous_call_target` | `incomplete_call_graph` | |
| `c.c` `solo_c` | 0 | `incomplete_call_graph` | |
| `lost.c` `lost` | `missing_build_profile` | `missing_header` | rule 1: not built in `p`, its E is withheld in `q` |

## `lcm report --group-by file`

A file's row aggregates its functions' values (function distribution): the sum, or the first
unavailable reason, or `not_applicable` when none of its functions is in the target set.
`b.c` in `p`: 0 (`amb`, `twin`); `c.c` in `p`: `ambiguous_call_target` (`loop_c`); `lost.c` in
`p`: `not_applicable`, in `q`: `missing_header`; `b.c` in `q`: `incomplete_call_graph`.
