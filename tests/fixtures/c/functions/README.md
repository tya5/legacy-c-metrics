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
- `ambiguous.c` (ADR-025 R2: a function is a (`{`, `}`) pair): the `{` of line
  1 is closed by the `}` of line 3 in one arm and by the one of line 5 in the
  other, so `different_end` is two functions, [1,1]–[3,13] (LOC 3) and
  [1,1]–[5,13] (LOC 5), whose IDs differ in the condition path of their `}`
  (`#if` of line 2, `#else` of line 4). Lines 9–14 have an opening `{` and head
  in each arm and a common `}`: two functions, [9,1]–[14,1] (LOC 6, no
  parameter) and [11,1]–[14,1] (LOC 4, one parameter), both with the path of
  the `}` (none). Lines 16–22 split one header over two arms of a group
  inside the parameter list: still no unique range (ADR-025 R3). The final
  no-else choice has an implicit empty alternate: where the arm opens the
  `if` block, the last `}` closes it and the function is open at the end of the
  file, which no translation unit allows. That combination is dropped, so
  `implicit_alternative` is one function (24–29, LOC 6) and only the arm that
  nothing else enters, the `if (check()) {` of line 26, is an
  `ambiguous_source_range`. The definitions on lines 7, 15 and 23 are
  independent of all this. S is `unproven_source_structure` for each pair of
  `different_end`/`different_start` and for `implicit_alternative`: the scan of
  the range opens or closes a conditional group the range does not contain,
  or one arm closes the function's block and the other does not. All 29
  physical lines contain code tokens (including directives); none contain
  comments.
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
`ambiguous.c` loses `split` (line 16) first; `unsupported.c` loses
the candidate on line 5 first; `first_loss.c` has an unsupported declarator on
line 1 before an ambiguous arm on line 3 (the `)` of `int bad(void));` closes
nothing, as in `stray_paren.c`), so the reason is
`unproven_source_structure`. Directives: 11/29, 0/8, 2/5 respectively; the
recorded functions without an unproven S are all certain (S 1, R 1).

- `leading_word.c` (ADR-001, leading identifiers): `WORD_A` on line 2 is only
  in the `#ifndef SKIP` group that closes on line 3, and both paths reach the
  same `{` with the same rest of the head, so `found` starts at line 4 (the
  common head, one line: LOC 1), as does `common` (lines 18–20, LOC 3; the
  `WORD_B` of lines 15–17 is not part of it). The word is not counted in
  FUNCTION_LOC. Counter-examples stay `ambiguous_source_range` with no record:
  `not_word` (the arm adds `static`, a specifier, lines 5–8) and `type_arms`
  (the arms differ in the return type, lines 9–14). Directives: 9 over 20
  SLOC.

- `pairs_do_while.c` (ADR-025 R2, pattern A): the `do {` of line 4 and the
  `} while` of line 8 are in two groups of the same condition. Of the four
  combinations of arms, the one that opens the block and does not close it
  leaves the function open at the end of the file, and the one that closes it
  without opening it closes the function on line 8 and leaves the `}` of line
  11 with nothing to close. Both are dropped; the other two (both arms or
  neither) agree. `guarded` is one function, [1,1]–[11,1] (LOC 11, one
  parameter), and every arm is entered by a combination that stays, so no
  range is lost. Its S is `unproven_source_structure` (the scan of the range
  has the block closed in only some arms); `after` is S 1. FUNCTION_COUNT 2,
  S aggregates `unproven_source_structure`, MAX_FUNCTION_LOC 11, AVG 6.
  Directives: 4 over 12 SLOC.
- `pairs_elif_blocks.c` (pattern A'): each of the three arms opens the `if`
  block that line 10 closes; with none taken (no `#else`) line 10 would close
  the function and line 12 would close nothing, so that combination is dropped.
  `pick` is [1,1]–[12,1] (LOC 12), `after` S 1; the arms are all entered by
  the remaining combinations. S of `pick` is unproven for the same reason.
  FUNCTION_COUNT 2, MAX 12, AVG 6.5. Directives: 4 over 13 SLOC.
- `pairs_shared_tail.c` (pattern B): the head of `send_chk` and the end of
  `send` are inside the arm, and the `}` of line 8 closes whichever `{` is
  open. Three pairs, so three functions: `send` [1,1]–[4,1] (LOC 4, the ID's
  path is the arm of line 2), `send` [1,1]–[8,1] (LOC 8, without the arm, path
  none) and `send_chk` [5,1]–[8,1] (LOC 4, two parameters). `after` is S 1.
  Each range holds a conditional group that is not whole in it, so S of the
  three is `unproven_source_structure`. FUNCTION_COUNT 4, MAX 8, AVG 17/4.
  Directives: 2 over 9 SLOC.
- `pairs_dead_arm.c` (pattern Z): the `#if 0` arm opens an `if` block no `}`
  of the arm closes. The combination that takes it leaves the function open at
  the end of the file and is dropped (`#if 0` is not evaluated); `check` is
  [1,1]–[9,1] (LOC 9, S unproven: the arm opens a block the range closes only
  in it). The one arm only that combination enters is line 3, columns 3–12
  (`if (!ok) {`), the only `ambiguous_source_range`: FUNCTION_COUNT and the
  S aggregates of the file are unknown with that reason. `after` is S 1.
  Directives: 2 over 10 SLOC.
- `stray_paren.c` (pattern E, the lwIP `ipv6cp.c` shape): the `)` closing
  nothing on line 3 is in an arm whose only state it makes impossible, so
  there is no other state of the arm to keep (the arms not taken are not
  evidence about its tokens) and the token is reported and skipped as before.
  ADR-025 does not rescue it: the statement, line 3 columns 1–29, is the one
  `ambiguous_source_range`; `before` and `after` keep their records (S 1,
  LOC 1). The file's function aggregates are unknown with that reason.
  Directives: 2 over 5 SLOC.
