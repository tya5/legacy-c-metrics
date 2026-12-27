# HALSTEAD_VOLUME and MAINTAINABILITY_INDEX (ADR-052)

Hand-derived in `k.c`, one function at a time. The function range is the head
start to the closing brace; directives and comments are not read; every arm of a
conditional group is read once; keywords other than `sizeof`, `_Alignof` are
neither operators nor operands; `,` `;` `{` `}` `...` are not counted.

N1/N2 are the total operator/operand occurrences, n1/n2 the distinct ones,
`Volume = (N1+N2) * log2(n1+n2)`. `BC` is the function's `S_COMPLEXITY` (ADR-004),
`SLOC` the lines of the range with a code token (a directive line has code tokens).
`MI = clamp(0, 100, 100 * (171 - 5.2 ln Volume - 0.23 BC - 16.2 ln SLOC) / 171)`.

| function | operators (kind: count) | operands (distinct: count) | N1 | n1 | N2 | n2 | N | n | BC | SLOC |
|---|---|---|---|---|---|---|---|---|---|---|
| `empty` | `()`:1 | empty:1 | 1 | 1 | 1 | 1 | 2 | 2 | 1 | 1 |
| `ptr` | `()`:1, `*`:3 | ptr:1 p:2 k:2 | 4 | 2 | 5 | 3 | 9 | 5 | 1 | 4 |
| `paren` | `()`:2, `+`:1, `*`:1 | paren:1 a:3 b:3 twice:1 0:1 | 4 | 3 | 9 | 5 | 13 | 8 | 2 | 6 |
| `pick` | `()`:1, `?:`:1 | pick:1 c:2 16:2 | 2 | 2 | 5 | 3 | 7 | 5 | 2 | 4 |
| `suffix` | `()`:1, `+`:1 | suffix:1 16:1 16u:1 | 2 | 2 | 3 | 3 | 5 | 5 | 1 | 1 |
| `arms` | `()`:1, `+`:1, `-`:1 | arms:1 x:3 1:2 | 3 | 3 | 6 | 3 | 9 | 6 | 1 | 8 |
| `macro` | `()`:2, `+`:1 | macro:1 v:2 CHECK:1 LIMIT:1 | 3 | 2 | 5 | 4 | 8 | 6 | 1 | 4 |
| `member` | `()`:1, `*`:1, `->`:2, `[]`:1, `+`:1, `.`:1 | member:1 pair:1 p:3 i:2 v:1 w:1 n:1 | 7 | 6 | 10 | 7 | 17 | 13 | 1 | 4 |
| `lits` | `()`:1, `==`:3, `\|\|`:2, `sizeof`:2 | lits:1 c:3 'a':2 "ab":2 | 8 | 4 | 8 | 4 | 16 | 8 | 3 | 4 |
| `widen` | `()`:1 | widen:1 a:2 | 1 | 1 | 3 | 2 | 4 | 3 | 1 | 1 |

Notes per function.

- `empty`: `void empty(void) {}` has the call paren after `empty` and the operand
  `empty`; the `void`s and `{}` are not counted.
- `ptr`: the unary `*p`, the binary `p * k` and the declarator `*p` are one
  operator kind `*` (three occurrences).
- `paren`: `paren (` and `twice (` are calls (an identifier before `(`); `if (`
  and the grouping `return (` are not. Operands in order: `paren`, `a`, `b`
  (head), `a` (the `if`), `a`, `b` (the group), `twice`, `b`, `0`: nine
  occurrences, five distinct. The `if` makes BC 2; SLOC 6.
- `pick`: `?` is `?:` (the `:` is not counted); `0x10` and `16` are the same
  operand (16 twice).
- `suffix`: `16` and `16u` differ (the suffix changes the type): three operands.
- `arms`: both arms are read once, so `x` is read 3 times (head, `x + 1`,
  `x - 1`) and `1` twice; `#if A`, `#else`, `#endif` are not read. BC is 1 (the
  group is not a decision, ADR-001); SLOC 8: directive tokens are code tokens
  (`tests/fixtures/c/lines`), so the three directive lines count with the head,
  `{`, the two `return` lines and `}`.
- `macro`: `CHECK(v)` is read as written (`CHECK` an operand, its `(` a call);
  `LIMIT` is an operand; the macro definitions are outside the function.
- `member`: `->` twice, `[` is `[]`, `.` once; `struct` is a keyword, `pair` an
  operand.
- `lits`: `'a'` and `'\x61'` are one operand, `"ab"` and `"a\x62"` are one
  operand; `sizeof (` is `sizeof` only (the paren is not a call). `c` is read
  three times (head and two comparisons). The two `||` make BC 3.
- `widen`: the cast's `(` follows `return` and is not counted.

## Values

`Volume = N * log2(n)` and `MI` (BC and SLOC from the table; `ln` natural):

| function | N | n | Volume |
|---|---|---|---|
| `empty` | 2 | 2 | 2 |
| `ptr` | 9 | 5 | 9 log2 5 |
| `paren` | 13 | 8 | 39 |
| `pick` | 7 | 5 | 7 log2 5 |
| `suffix` | 5 | 5 | 5 log2 5 |
| `arms` | 9 | 6 | 9 log2 6 |
| `macro` | 8 | 6 | 8 log2 6 |
| `member` | 17 | 13 | 17 log2 13 |
| `lits` | 16 | 8 | 48 |
| `widen` | 4 | 3 | 4 log2 3 |

`MI` of `paren` for example: `100 * (171 - 5.2 ln 39 - 0.23 * 2 - 16.2 ln 6) / 171`.
The test writes the table's N, n, BC and SLOC and computes both formulas.

Unavailable S: when `S_COMPLEXITY` of a function is unknown (the
`source_complexity/unknown.c` fixture), both metrics are unknown with the same
reason and no value.
