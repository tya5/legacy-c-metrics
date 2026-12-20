# Source-only conditional metrics (ADR-001/004/006, issue #13)

Tuple order: `(PP_BRANCH_COUNT, PP_ELIF_COUNT, PP_DEPTH, P_COMPLEXITY)`.
`P_COMPLEXITY = 1 + branches + elifs + raw #if/#elif &&/|| tokens` per
physical file. All arms contribute once; `#else` and `#endif` only affect
structure. These are file/P values without a build profile, not the results
of preprocessing or of checking arbitrary condition syntax.

| Input | Hand-derived tuple and rationale |
|---|---|
| `conditional_crlf.c` | `(3,1,2,7)`: openings on 3, 4 and 14; the second opens inside `#if 0`. One `#elif` spans lines 7–8 (CRLF splice), with two logical operators. The replacement list, string and comment do not add points. |
| `../lines/empty.c`, `../functions/ordinary.c`, `pragma.c` | `(0,0,0,1)`: no conditionals; a nonconditional pragma is ignored. |
| `macro.c` | `(1,0,1,2)`: `TEST` is unexpanded; the `&&` in its definition contributes zero. The apparent `#if G || H` is part of a continued replacement list, not a directive. |
| `not_validated.c` | `(2,1,1,5)`: two starts, one elif, one written `&&`, no full expression or trailing-token validation. |
| `orphan_elif.c` | `(0,1,?,?)`: the written `#elif` is counted, but has no opening. |
| `orphan_else_endif.c` | `(0,0,?,?)`: two unmatched directives. |
| `arm_order.c` | `(1,1,?,?)`: the second `#else` and the later `#elif` are both after an `#else`. |
| `unclosed.c` | `(1,0,?,?)`: no `#endif`, but `kept` has an independent, single-line function range. |
| `missing_operands.c` | `(3,1,1,?)`: empty `#if` (comment only), empty `#elif`, nonidentifier `#ifdef`, empty `#ifndef`; all starts have matching ends. |
| `unsupported_arms.c` | `(1,0,?,?)`: extension arms do not count as `#elif`. Both unknown reasons are `unsupported_language_extension`. |
| `mixed_structure.c` | `(1,0,?,?)`: isolated `#endif` plus extension; structure takes precedence for both reasons. |
| `mixed_operand.c` | `(1,0,?,?)`: empty `#if` plus extension; depth's reason is the extension, complexity's is the missing operand. |
| `../functions/state_limit.c` | `(13,0,1,14)`: 7 opens through line 38 and 6 more after the function scan stops; all P values remain available. LOC is 73 and only `kept` is published. |

`?` denotes `unknown` with `value:null`, not zero. Malformed structure
invalidates depth and complexity; a missing mandatory operand invalidates
only complexity. In either case the reason is `ambiguous_source_range` for
an affected value, ahead of `unsupported_language_extension` if both apply.
`malformed_pp_conditional` and `unsupported_pp_conditional` warnings preserve
both causes and location; partial snapshots still exit 0. Locations are
1-based inclusive physical byte ranges (unclosed conditional: opening to
last source token). Opening/elif counts, LOC and independent functions/files
are preserved. The fixture preserves literal CRLF in Git.
