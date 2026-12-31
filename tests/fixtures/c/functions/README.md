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
  [1,1]–[5,13] (LOC 5), whose IDs differ in their `}` ([3,13] and [5,13]) and
  in its condition path (`#if` of line 2, `#else` of line 4); both have the `{`
  of [1,25]. Lines 9–14 have an opening `{` and head
  in each arm and a common `}`: two functions, [9,1]–[14,1] (LOC 6, no
  parameter) and [11,1]–[14,1] (LOC 4, one parameter), both with the path of
  the `}` (none). Lines 16–22 split one header over two arms of a group
  inside the parameter list: one `{`, so one function `split`, [16,1]–[22,16]
  (LOC 7), whose name is `split` in both arms and whose parameter count is
  unknown (`ambiguous_source_range`: a group is inside the list, ADR-025 R3).
  Its ID signature is `int split ( int x long x )`, the tokens of both arms.
  The final
  no-else choice has an implicit empty alternate: where the arm opens the
  `if` block, the last `}` closes it and the function is open at the end of the
  file, which no translation unit allows. That combination is dropped, so
  `implicit_alternative` is one function (24–29, LOC 6) and only the arm that
  nothing else enters, the `if (check()) {` of line 26, is an
  `ambiguous_source_range`. The definitions on lines 7, 15 and 23 are
  independent of all this. S of every pair is 1 and STATEMENT_COUNT 1, each
  counting the one arm of a cut group that its pair passes through (ADR-025
  supplement, Issue #65): `different_end` [1,1]–[3,13] counts `return 0;` of
  line 3 and [1,1]–[5,13] `return 1;` of line 5; both `different_start` count
  `{ return 0; }` of lines 9 or 11 and 13–14 (the other arm's head is not in
  the range of either); `implicit_alternative` passes through no arm of the group of lines
  25–27 (the combination that takes it is dropped), so it counts `{ return 0;
  }` of lines 24 and 28–29. S of `split` is 1. The file's function
  aggregates stay unknown: the `if (check()) {` of line 26 is still an
  `ambiguous_source_range`. All 29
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
- `equivalent_headers.c` (ADR-025 R3): seven choices change the spelling's
  physical positions but never the `const` tokens. Every arm's head is a
  function head (`int const… f(void)`) with the same name and parameters, so
  the declaration at lines 1–37 is one function from line 1, the first token
  of any head, to the `}` (LOC 37); it triggers no state limit. Its ID
  signature has the 14 `const` of the seven choices, both arms of each, in
  order of appearance. `kept` is line 38 and `alternate` (the two arms of
  lines 39–43 share one `{`) is [40,1]–[44,20] (LOC 5), the first token being
  the one on line 40. No diagnostic.
- `macro_recovery.c`: the unmatched `)` on line 2 needs expansion to pair;
  the explicit `{…}` balances independently; its head was not read, so it is
  `unsupported_source_function_declarator` (ADR-108). `ok` is [3,1]–[3,26]
  (one line).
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
`ambiguous.c` loses `implicit_alternative`'s arm (line 26) first; `unsupported.c` loses
the candidate on line 5 first; `first_loss.c` has an unsupported declarator on
line 1 before an ambiguous arm on line 3 (the `)` of `int bad(void));` closes
nothing, as in `stray_paren.c`), so the reason is
`unproven_source_structure`. Directives: 11/29, 0/8, 2/5 respectively; the
recorded functions without an unproven S are all certain (S 1, R 1).

- `leading_word.c` (ADR-001 leading words, kept by ADR-025 R3; derived by
  hand): where the heads of the arms differ only by plain identifiers (no
  specifier, no parenthesis) that sit in a group closed before the rest of the
  head, and the rest is the same, the function starts at the common rest and
  the signature is that range. `found`: `WORD_A` (line 2) is in the group of
  lines 1–3, so the function is [4,1]–[4,29] (LOC 1), signature `int found (
  void )`. `common`: `WORD_B` (line 16) likewise, [18,1]–[20,1] (LOC 3, one
  parameter), `int common ( int a )`. `packed_after` is the form of lwIP
  `lwip_init`: `PACK_END` (line 23) follows a `;` inside the group of lines
  21–24, and lines 25–27 are a group with only a directive; the function is
  [28,1]–[28,35] (LOC 1), `void packed_after ( void )`, not the range from line
  23. The other forms use R3's first token of any head: `not_word`: `static`
  (line 6) is a specifier, so it is a head by itself, [6,1]–[8,32] (LOC 3),
  `static int not_word ( void )`; `type_arms`: the arms differ in the return
  type, `long` and `int`, [10,1]–[14,29] (LOC 5), `long int type_arms ( void
  )`. All five names agree across the arms, so there is no warning and no
  ambiguous range. Directives: 14 over 28 SLOC. The file's aggregates: 5
  functions, S 5 (total), maximum 1, mean 1; maximum LOC 5, mean 2.6.

- `heads.c` (ADR-025 R3 and R4, by hand): `before` (line 1) and `after` (line
  41) are independent one-line functions. Lines 2–10: `static void *` is common;
  the arms give `first_name(int a)` and `second_name(long a, int b)` before the
  same `{`. It is one function from line 2 to the `}` of line 10 (LOC 9) with no
  name (the names differ) and the warning `function_name_varies` over
  [2,1]–[10,1] naming both; the lists differ, so PARAMETER_COUNT is unknown
  (`ambiguous_source_range`); the signature is `static void * first_name ( int
  a ) second_name ( long a , int b )`; S is 1 (`return`). The warning does not
  make the file partial. `kept_name`, lines 11–17: the `static` of line 12 is in
  one arm only (`static int kept_name(void)` or `int kept_name(void)`): the
  name is kept, the parameter count is 0 (both lists are `void`), the function
  starts at the `static` (line 12, LOC 6), signature `static int kept_name (
  void )`. `list_fork`, lines 18–27: a group is inside the parameter list (`int
  a, int b` or `int a`), so the name is kept and the parameter count is
  unknown; LOC 10; the signature is the tokens of both arms, `int list_fork (
  int a , int b int a )`. `whole`, lines 28–35: both arms are whole heads of the
  same name with different lists: it starts at the first head (line 29), LOC 7,
  parameter count unknown, signature `int whole ( int a ) int whole ( int a ,
  int b )`. `after_macro`, lines 36–40: the call `MEMPOOL_DECLARE(pool, 4)`,
  which is not separated from the head by `;` or `}`, is part of the
  declaration: the function starts on line 36 (LOC 5), has no parameter, and
  its signature is `MEMPOOL_DECLARE ( pool , 4 ) int after_macro ( void )`. Every
  function's S is 1 and the file is complete.

- `pairs_do_while.c` (ADR-025 R2, pattern A): the `do {` of line 4 and the
  `} while` of line 8 are in two groups of the same condition. Of the four
  combinations of arms, the one that opens the block and does not close it
  leaves the function open at the end of the file, and the one that closes it
  without opening it closes the function on line 8 and leaves the `}` of line
  11 with nothing to close. Both are dropped; the other two (both arms or
  neither) agree. `guarded` is one function, [1,1]–[11,1] (LOC 11, one
  parameter), and every arm is entered by a combination that stays, so no
  range is lost. The two combinations that are dropped for the pair are dropped
  for S too (ADR-018, ADR-025 R2): the scan reads the range as both arms or
  neither, and counts the `do` of line 4 once. S of `guarded` is 2 (the loop),
  one return, nesting 1, four statements (`int i = 0;`, `do`, `i += n;`,
  `return i;`); `after` is S 1. FUNCTION_COUNT 2, S total 3, MAX 2, AVG 1.5,
  MAX_FUNCTION_LOC 11, AVG 6. Directives: 4 over 12 SLOC.
- `pairs_elif_blocks.c` (pattern A'): each of the three arms opens the `if`
  block that line 10 closes; with none taken (no `#else`) line 10 would close
  the function and line 12 would close nothing, so that combination is dropped.
  `pick` is [1,1]–[12,1] (LOC 12), `after` S 1; the arms are all entered by
  the remaining combinations. S of `pick` counts the three `if`s, one per arm,
  and the two returns: S 4, nesting 1, five statements; the combination with
  none taken is not a state of the range. FUNCTION_COUNT 2, S total 5, MAX 4,
  AVG 2.5, MAX LOC 12, AVG 6.5. Directives: 4 over 13 SLOC.
- `pairs_shared_tail.c` (pattern B): the head of `send_chk` and the end of
  `send` are inside the arm, and the `}` of line 8 closes whichever `{` is
  open. Three pairs, so three functions: `send` [1,1]–[4,1] (LOC 4, the ID's
  path is the arm of line 2), `send` [1,1]–[8,1] (LOC 8, without the arm, path
  none) and `send_chk` [5,1]–[8,1] (LOC 4, two parameters). `after` is S 1.
  Each range cuts the group of lines 2–6, so it counts only the arm its pair
  passes through (ADR-025 supplement, Issue #65): `send` [1,1]–[4,1] counts the
  arm, `{ return send_chk ( p , 0 ) ; }`; `send` [1,1]–[8,1] passes through
  none, `{ return p ; }`; `send_chk` the tokens after the `{` of line 5 (the
  `#endif` is ignored). S is 1 and STATEMENT_COUNT 1 for each. FUNCTION_COUNT 4,
  S total 4, MAX 1, AVG 1; MAX LOC 8, AVG LOC 17/4. Directives: 2 over 9 SLOC.
- `two_ends.c` (Issue #72, the shape of lwIP `lcp_resetci`): the `{` of line 1
  ends at line 6 when the arm of line 2 is not taken (the arm of line 7 then
  opens `tail`), and at line 11 when it is (line 6 closes its `if`, and `tail`
  is not there). Neither `}` is in an arm, so `pick` [1,1]–[6,1] (LOC 6) and
  `pick` [1,1]–[11,1] (LOC 11) have the same head, signature, path (none) and
  `{` ([1,17]); only the `}` ([6,1] and [11,1]) tells their IDs apart. The third
  function is `tail` [8,1]–[11,1] (LOC 4, braces [8,17] and [11,1]). An ID is
  `["PATH",[line,column] of the head,"signature",[condition path],[[line,column]
  of the {,[line,column] of the }]]` (ADR-025). Without `-DA` (profile p) the
  first `pick` is compiled, with no branch (E 1); with it (profile q) the second,
  with the `if` of line 3 (E 2); each is `not_applicable` in the other profile.
- `bound_conditions.c` (ADR-025 supplement, Issue #114; the three shapes of lwIP `lcp.c`
  at lines 756/762, 1772–1788 and 1994/2005): each pair of groups with the same
  directives (`#ifdef MULTI` twice; `#if EAP` four times; `#if CHAP` three times)
  has no `#define`, `#undef`, `#include` or `#pragma` between, so a combination
  takes the same arm in each, and every function's braces balance in its own
  range: `reset` [1,1]–[10,1] (LOC 10), `reject` [12,1]–[29,1] (LOC 18),
  `request` [31,1]–[42,1] (LOC 12), and nothing else. Without the binding,
  `#ifdef MULTI` taken at line 3 and not at line 7 leaves `reset` open, and the
  `#if EAP` not taken at line 13 and taken at line 25 closes it again, so
  `reset` would also be [1,1]–[29,1]; that combination is no translation unit.
- `bound_changed.c`: the same shape, but a `#define` is between the two groups
  of each function (lines 5 and 16), so neither pair is bound; the group of line
  6 and that of line 13 have nothing between and are bound. The combinations
  that stay are those of R2 under that one binding: (2, 6, 13, 17) taken, none
  taken, and line 2 taken with line 6 (so 13) not and line 17 taken. `first` is
  [1,1]–[10,1] (LOC 10) and [1,1]–[21,1] (LOC 21), `second` [12,1]–[21,1]
  (LOC 10). Every arm is entered by a combination that stays: no
  `ambiguous_source_range`.
- `bound_line.c`: the conditions name `__LINE__`, so no group is bound, and the
  four groups combine freely as in R2: `one` [1,1]–[9,1] (LOC 9) and
  [1,1]–[19,1] (LOC 19, line 2 taken, line 5 not, line 12 not, line 15 taken),
  `two` [11,1]–[19,1] (LOC 9). No `ambiguous_source_range`.
- `bound_many.c`: seven conditions `#if A` … `#if G`, each twice, the second
  time bound to the first. After the first seven groups the combinations hold
  2^7 = 128 bindings over the same braces; states that differ in the arms of
  one condition only are joined with the union of those arms, which allows
  exactly the choices of both, so they fold into one state and stay under the
  limit of 64. `many` is [1,1]–[46,1] (LOC 46), no diagnostic.
- `bound_dropped.c`: the group of line 4 is bound to that of line 8 (nothing
  between), which a state that takes `#if X` does not pass; the `#define` of
  line 13 drops every choice of the states that pass it, so the group of line
  14 is free. Combinations that stay (X, A at 4, A at 14, B):
  (taken, taken, taken, not), (taken, not, not, not) and (not, -, taken, not)
  close `f` at 22; (taken, not, taken, taken) closes `f` at 15 and makes `g`
  of lines 18–22. Every other combination leaves a `{` open or a `}` alone and
  is dropped; each arm it enters is also entered by one that stays: no
  `ambiguous_source_range`. `f` is [1,1]–[15,1] (LOC 15) and [1,1]–[22,1]
  (LOC 22), `g` [18,1]–[22,1] (LOC 5). Carrying the choice "not taken" of
  line 4 past the `#define` would forbid line 14 and lose `f` 1–15 and `g`.
- `bound_nested.c`: seven nested pairs `#if An` / `#if Bn`, each pair twice.
  After a pair, the states that took `An` hold `Bn` taken and `Bn` not taken;
  joined, every way of `Bn` is allowed, so `Bn` is not held, and then `An`
  taken and not taken join likewise: one state. Holding a condition whose
  arms are all allowed would keep {`An` not taken} and {`An` taken, `Bn`
  either} apart (two keys differ), 2^7 = 128 states over the limit of 64.
  `nested` is [1,1]–[74,1] (LOC 74), complete, no diagnostic.
- `pairs_dead_arm.c` (pattern Z): the `#if 0` arm opens an `if` block no `}`
  of the arm closes. The combination that takes it leaves the function open at
  the end of the file and is dropped (`#if 0` is not evaluated); `check` is
  [1,1]–[9,1] (LOC 9). Its pair passes through no arm of the group of lines
  2–4, so S counts `{ if (ok) { return 1; } return 0; }` (ADR-025 supplement,
  Issue #65): S 2, one branch, nesting 1, two returns, three statements. The one arm only that combination enters is line 3, columns 3–12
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

- `cut_groups.c` (ADR-025 supplement, Issue #65; the shape of lwIP `ip4_output_if`,
  by hand): the `#if OPT` of line 3 is closed by the `#endif` of line 9, and
  lines 5 and 8 hold a `}` and a `{`, so the `{` of line 2 closes at line 5
  (`OPT` set) or at line 20 (not set), and the `{` of line 8 only closes at
  line 20. Three functions. (2, 5), `output` [1,1]–[5,1] (LOC 5): the range
  cuts the group at its `#endif`, so the one arm it is in is counted and the
  directive is not: `{ return p + 1; }`, S 1, one statement. (2, 20),
  `output` [1,1]–[20,1] (LOC 20): the pair takes none of the arm of line 3, so
  lines 3–9 are not counted; lines 10–19 hold two groups' worth of arms that
  all stay: S 1 + `if (p)` + `if (used)` = 3 (the `return`s add nothing),
  seven statements (`int used = p;`, `if (p)`, `used = 0;`, `return used + 1;`,
  `if (used)`, `used = 2;`, `return used;`; the compound statements add
  none). (8, 20), `output_opt` [7,1]–[20,1] (LOC 14, two parameters): the same
  tokens after the `{`, so S 3 and seven statements. `unmatched` [22,1]–[31,1]
  (lines 22–31, LOC 10, one parameter): whether `A`
  is set or not, the `{` of line 23 closes at line 31, so one pair and every
  arm is counted. The two groups of lines 24 and 28 are not correlated by the
  scan: the arm of line 25 taken with the `}` of line 29 not, and the reverse,
  leave the block open or close the function on line 29, so they are not
  states of the range and are dropped (below). S 2 (`if (x)`), one return,
  nesting 1, two statements.

- `arms_closed.c`, `arms_chain.c`, `body_defines.c` (ADR-018
  and ADR-025 R2; one function each, in separate files because the arms of
  one function would otherwise combine with those of another): a combination
  of arms that no translation unit can read is not a state of the range. S
  drops a state at the token that it cannot continue (an `else` without an
  `if`, a `}` that closes nothing, a token after the function's block has
  closed) and at the last `}` when it is still open;
  the function is unproven only if no state is left. `arms_closed.c`
  `closed_by_arms` [1,1]–[13,1] (LOC 13): the group of lines 3–7 opens the
  `else` block that the group of lines 9–11 closes. The combinations (taken,
  not taken) and (not taken, taken) leave the block open or close the function
  on line 10, so they are dropped; both taken and both not taken agree. S 2
  (`if (x)`), two returns, nesting 1, four statements (`if`, `return 1;`,
  `x = 2;`, `return x;`). `arms_chain.c` `chain` [1,1]–[17,1] (LOC 17): the
  `else` of line 9 follows the `if` block of lines 4–6 only when `A` is taken;
  where it is not, the `else` has no `if` and that combination is dropped. S 2
  (`if (x > 0)`; the `else` is not a point), three returns, nesting 1, four
  statements (`if`, `return 1;`, `return 2;`, `return 0;`). `body_defines.c`
  `defines` [1,1]–[10,1] (LOC 10): the two
  `#define`s are not structure; S 1, one return, no nesting, three statements
  (`x += STEP;`, `x += STEP2;`, `return x;`).

- `arms_unread.c` `unread` [1,1]–[13,1] (LOC 13; ADR-018): the `if` of line 4
  has a macro as its header (`unlikely(x)` without parentheses around the
  condition), so in the arm of lines 3–7 no combination can continue at line 4
  and all of its states are dropped; the `#else` arm of lines 8–10 alone would
  give S 2. The arm of lines 4–6 would not be counted, so S is unproven (the
  function's range and LOC stay). Dropping combinations never drops an arm:
  every arm that has tokens must be entered by a combination that is left.
  Every other fixture of this file that drops combinations
  (`arms_closed.c`, `arms_chain.c`, `pairs_do_while.c` `guarded`,
  `pairs_elif_blocks.c` `pick`, `cut_groups.c` `unmatched`) keeps each arm in
  a combination that is left, so they are proven.

- `macro_blocks.c` (ADR-018; three functions): a statement `NAME(args)` followed
  by `{` is a macro call and a compound statement: the macro is opaque and not
  a point, no nesting is added, and a following `else` attaches to the block.
  `each` [1,1]–[12,1] (LOC 12): the block of lines 3–7 holds an `if` and a
  return; then another `if` with a return and `return 0;`. S 3 (two `if`s),
  three returns, nesting 1 (the macro adds none), five statements (the two
  `if`s and three returns). `other` [14,1]–[22,1] (LOC 9): `CHECKED(x) { … }
  else { … }`: the `else` is not a point and the macro is not one either: S 1,
  one return, no nesting, three statements (`x = 1;`, `x = 2;`, `return x;`).
  `nested` [24,1]–[34,1] (LOC 11): an `if` that holds a macro block that holds
  an `if`: S 3, two returns, nesting 2 (the inner `if` is in the outer `if`;
  the macro adds none), four statements (two `if`s, two returns). The
  textual S can be lower and NESTING_DEPTH can be smaller than E's, because
  the macro may hide a loop (ADR-018).
