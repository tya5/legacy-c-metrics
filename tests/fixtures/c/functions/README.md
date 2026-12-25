# FUNCTION_LOC fixture derivation

ADR-001/004/006 and issue #12: positions are 1-based physical byte columns;
start at the first declaration token and include the closing brace, not the
trailing comment. `FUNCTION_LOC = end_line - start_line + 1`.

- `ordinary.c`: declarations, pointer object, initializer, literal and comment
  add no definition. `plain` spans [6,3]–[11,3] (6 lines, including the blank
  line); `typed` and `empty` each start in column 1 and end on their own line.
  The two-byte `é` in `empty` makes the brace byte column 32.
- `arms.c`: unused macro replacement lists can contain unmatched delimiters,
  including on continued lines. `same` is one line in each of three arms (including one whose directive follows a comment)
  (lines 5, 7, 9). All count, even `#if 0`. `common` starts on line 11 and
  closes on 17 (7 lines); the choice stays inside its shared body. The nested
  choice has independent one-line definitions at lines 20 and 22.
- `ambiguous.c`: lines 1–5 have a shared start but two closing braces; lines
  9–14 have alternative starts but a common closing brace; lines 16–22 split
  the header. No one physical range/ID is inferred for those candidates; only
  the definitions on lines 7, 15 and 23 are certain. The final no-else choice has an implicit empty alternate: the last `}` could close the internal block or the function. All 29 physical lines
  contain code tokens (including directives); none contain comments.
- `unsupported.c`: line 1 (`__attribute__` prefix), lines 2–4 (K&R declaration
  list) and line 6 (`unknown(T)`, a lone identifier list) are accepted by the
  physical head rule (see `../function_shapes/README.md`): `attributed`
  (line 1), `old` (2–4) and `unknown` (6) are functions. The candidates on
  lines 5 (function returning a function pointer) and 7 (parenthesized direct
  declarator) are still unsupported; line 8 is a plain definition.
- `macro_boundary.c`: line 4 is certain; line 5 would require macro expansion
  even to obtain the parameter-list delimiters. The opening brace on line 6
  has no physical closing brace; `CLOSE` must not be expanded/inferred.
- `shared_inner_close.c`: both arms open one inner block; only the blocks'
  starts differ. The shared line 8 closes the selected inner block, while
  [1,1]–[10,1] is a unique outer function range (10 lines, complete).
- `equivalent_states.c`: seven binary choices, but each opens exactly one
  inner compound block in the same function. There is one structural state
  at each join, and the function spans all 46 lines.
- `state_limit.c`: seven binary choices each add either a `(` or `[` frame,
  for the first six choices, giving 64 distinct stacks. The seventh choice
  adds a brace in both arms, with different roles (compound/initializer), and
  the same trailing opener context. At line 38 a 65th state is needed. `kept`
  on line 1 and the 73 physical lines remain; no later function is inferred.
- `equivalent_headers.c`: seven choices change the spelling's physical
  positions but never the `const` tokens. The split declaration at lines
  1–37 remains ambiguous, without triggering the limit. Only `kept` on line
  38 is certain: `alternate` starts in two places (lines 40 and 42).
- `macro_recovery.c`: the unmatched `)` on line 2 needs expansion to pair;
  the explicit `{…}` balances independently. `ok` is [3,1]–[3,26] (one line).
  An unclosed recovery block on lines 4–5 cannot prove another definition.
- `brace_roles.c`: lines 1–9 open a compound or initializer at different
  arm sites; lines 10–19 put the different context before a shared `{`.
  Both ranges converge and are complete. `opaque_brace` spans lines 22–25:
  the possible compound literal does not make its outer boundary ambiguous.

- `linkage_block.c` (ADR-025 R1): `extern "C" {` at the top level is a linkage
  specification, not a function body; its `{` and the `}` that closes it are
  transparent. Lines 2–4 and 10–12 put the `{` and the `}` in two separate
  `#ifdef __cplusplus` groups. `inside` (lines 5–8: LOC 4, S2 from the `if`,
  B1, N1, R2, P1) and `helper` (line 9) are inside the block, `before` (line 1)
  and `after` (line 13) outside it; line 14 is an unguarded block with `plain`
  and `last` (line 15) follows it. Six functions, S_TOTAL 7, S_MAX 2, S_AVERAGE
  7/6, MAX_FUNCTION_LOC 4, AVG_FUNCTION_LOC 9/6; nothing is ambiguous. Directives:
  4 over 15 SLOC.

- `linkage_stray.c` (ADR-025 R1): the guard on lines 1–7 has one `{` and one
  `}`, so exactly one top-level `}` is a linkage block's. The `}` on line 11
  closes nothing (`broken` is complete on line 10) and stays an
  `ambiguous_source_range`, as in a file without `extern "C"`: the file's
  function set is unknown, while `ok` (LOC 1), `broken` (LOC 3, lines 8–10) and
  `after` (LOC 1) keep their records. Directives: 4 over 12 SLOC.

ADR-019 (file aggregates): when a function-shaped body of a file gets no
record, the file's function set is not known, so FUNCTION_COUNT, S_TOTAL,
S_MAX, S_AVERAGE, MAX_FUNCTION_LOC and AVG_FUNCTION_LOC are unknown, not 0
(table: `source_metrics.rs`). The reason is that of the first loss in source
order: `analysis_limit_exceeded` (state limit), `ambiguous_source_range`
(ambiguous range, closed or open to the end of the file) or
`unproven_source_structure` (`unsupported_source_function_declarator`; the
enum has no declarator reason and ADR-006 forbids calling standard C an
extension). `state_limit.c` stops at the state limit (the recorded `kept` stays
certain); `macro_boundary.c` loses `macro_header` (line 5) first;
`ambiguous.c` loses `different_end` (line 1) first; `unsupported.c` loses
the candidate on line 5 first; `first_loss.c` has an unsupported declarator on
line 1 before an ambiguous range on lines 2–7, so the reason is
`unproven_source_structure`. Directives: 11/29, 0/8, 3/8 respectively; the
recorded functions are all certain (S 1, R 1).

- `leading_word.c` (ADR-001, leading identifiers): `WORD_A` on line 2 is only
  in the `#ifndef SKIP` group that closes on line 3, and both paths reach the
  same `{` with the same rest of the head, so `found` starts at line 4 (the
  common head, one line: LOC 1), as does `common` (lines 18–20, LOC 3; the
  `WORD_B` of lines 15–17 is not part of it). The word is not counted in
  FUNCTION_LOC. Counter-examples stay `ambiguous_source_range` with no record:
  `not_word` (the arm adds `static`, a specifier, lines 5–8) and `type_arms`
  (the arms differ in the return type, lines 9–14). Directives: 9 over 20
  SLOC.
