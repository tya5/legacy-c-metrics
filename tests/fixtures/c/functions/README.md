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
- `unsupported.c`: the candidates starting on lines 1, 2, 5 and 6 respectively
  have a GNU attribute, an old-style declaration list, a function returning a
  function pointer, and a singleton identifier parameter. Line 7 uses a
  parenthesized direct declarator. Only line 8 is a supported definition.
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
  so after six there are 64 distinct stacks and at line 38 a 65th is needed.
  `kept` on line 1 and the 77 physical lines remain; no function record is
  inferred for the remainder from matching condition names or delimiters.
