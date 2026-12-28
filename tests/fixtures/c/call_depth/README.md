# ADR-075: `CALL_CHAIN_DEPTH` and `REALTIME_PATH_DEPTH`

The directory is the `--root`. Two profiles: `p` is `clang -c` of `a.c`, `b.c`, `c.c` and
`d.c`; `q` adds `clang -c lost.c`, which misses `absent.h` (the unit is partial and its E is
withheld). `lcm.toml` has `[embedded] isr_names = ["*_IRQHandler"]`. Every value below is
derived by hand from ADR-075, ADR-066, ADR-068 and ADR-046, not taken from a run.

## The graph (the same in `p` and `q`)

ADR-046's edges: a call binds to a definition in an analyzed file of the caller's unit (a
function edge), else to the one definition of its name with external linkage in the profile
(`leaf`, `three` and `self_rec` from `c.c` and `d.c`), else it is `ambiguous` (two or more
definitions: `twin` from `c.c`, defined in `a.c` and `b.c`) or `external` (no definition:
`ext_put`). A call through a pointer is `indirect`; a function passed as an argument
(`apply(wrap)`) is no call.

| Function | Edges | Depth (rules 3 to 6) |
|---|---|---|
| `util.h` `wrap` (`static inline`, read by `a.c` and `b.c`) | `ext_put` external | **1** (an external callee is a leaf) |
| `leaf`, `lonely`, `twin` (`a.c` and `b.c`) | none | **0** |
| `one` | `ext_put` external | **1** |
| `two` | `one`, `leaf` | **2** (through `one`) |
| `three` | `two` | **3** |
| `via_header` | `wrap`, `three` | **4** (`three`, not `wrap`'s 2) |
| `b_user` (`b.c`) | `wrap` | **2** |
| `self_rec` | `self_rec` | `recursive_call_path` (a call to itself) |
| `ping`, `pong` | each other | `recursive_call_path` (a component of two functions) |
| `to_cycle` | `ping` | `recursive_call_path` (it reaches a cycle without being in one) |
| `apply` | `f(1)` indirect | `indirect_call_path` |
| `to_apply` | `apply` | `indirect_call_path` (it reaches `apply`) |
| `fp_only` | `f()` indirect; nobody calls it | `indirect_call_path` (no node in the graph: its own edges decide) |
| `both` | `to_cycle`, `to_apply` | `recursive_call_path` (rule 4 before rule 5) |
| `calls_twin` (`c.c`) | `twin` ambiguous | `ambiguous_call_target` |
| `reach_amb` (`c.c`) | `calls_twin`, `three` | `ambiguous_call_target` (it reaches `calls_twin`) |
| `amb_and_rec` (`c.c`) | `calls_twin`, `self_rec` | `ambiguous_call_target` (rule 3 before rule 4) |
| `TIM2_IRQHandler` | `three` | **4** |
| `USART1_IRQHandler` | `to_cycle` | `recursive_call_path` |
| `DMA1_IRQHandler` | `lonely` | **1** |
| `odd_IRQHandler` (`d.c`) | `leaf` | **1** |
| `lost` (`lost.c`) | none | see rule 1 |

## Availability (ADR-075 order)

1. The function's `E_COMPLEXITY` unavailable: the same availability and reason. `lost` is not
   built in `p` (`missing_build_profile`) and its E is withheld in `q` (`missing_header`).
2. Any unit of the profile is partial: `unknown` / `incomplete_call_graph`. In `q` this is every
   other function, `lost.c` being partial.
3. to 6. As in the table above, in `p`.

## `REALTIME_PATH_DEPTH` (ADR-068's judgement)

| Function | Judgement | `p` | `q` |
|---|---|---|---|
| `TIM2_IRQHandler`, `USART1_IRQHandler`, `DMA1_IRQHandler` | handlers (`name *_IRQHandler`) | their depth: 4, `recursive_call_path`, 1 | `incomplete_call_graph` |
| `odd_IRQHandler` | unknown: the attribute `bogus` is unknown (`-Wunknown-attributes`) although the name matches | `unsupported_language_extension` (its `ISR_COMPLEXITY`) | the same |
| `lost` | none (no E function): `ISR_COMPLEXITY` is E's reading | `missing_build_profile` | `missing_header` |
| every other function | not a handler | `not_applicable` | `not_applicable` |

## `lcm report --group-by file`

Extrema over a file's functions: `b.c` in `p` has `CALL_CHAIN_DEPTH` 0 (`twin`) and 2
(`b_user`), so its maximum is **2**; its `REALTIME_PATH_DEPTH` values are all `not_applicable`,
and so is the row.
