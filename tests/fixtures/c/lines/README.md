# lines fixtures

Golden inputs for `LOC`/`BLOC`/`CLOC`/`SLOC`. Expected values are derived by hand
from `docs/decisions.md` ADR-004 「基本行・関数カウント」, not from tool output.
A line is covered by a token when the token (including a multi-line block comment
or a line-continued literal) spans it; blank = covered by no token and contains only whitespace.
`LOC` counts physical lines, `BLOC = LOC - blank`, `CLOC` = lines covered by a comment,
`SLOC` = lines covered by a code token (directive tokens are code tokens).

| file | LOC | BLOC | CLOC | SLOC | derivation |
|---|---|---|---|---|---|
| `mixed.c` | 10 | 8 | 6 | 4 | blank: lines 5, 7. Comment: lines 1-3 (one block comment, line 2 is inside it), 6, 8, 10. Code: lines 4, 6, 9 (the `//` is inside a string literal), 10. |
| `crlf.c` | 4 | 3 | 1 | 2 | `int a;\r\n\r\n// c\r\nint b;\rint c;` with no trailing newline. CRLF is one newline, the lone CR is whitespace, so line 4 is `int b;\rint c;`. Blank: line 2. Comment: line 3. Code: lines 1, 4. |
| `splices.c` | 4 | 3 | 0 | 2 | Line 1 contains a lone backslash before LF: the splice is not a token, but the backslash is not whitespace. Line 2 is blank. The string literal continues from line 3 to 4, so both lines contain code. |
| `empty.c` | 0 | 0 | 0 | 0 | 0 bytes: no lines. |

`crlf.c` is marked `-text` in `.gitattributes` so its bytes are not normalised.
