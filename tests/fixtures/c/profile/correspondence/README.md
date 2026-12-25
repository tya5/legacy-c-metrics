# Real frontend correspondence fixtures (#21)

`ast_function_correspondence` runs the public profile analysis (ADR-016) once
per profile (`--target=x86_64-unknown-linux-gnu`, `-DENABLE=0/1`) and checks
which source functions correspond to an E function, which are
`not_applicable`, and which E functions are `effective_only`. The separate
`function_correspondence` test exercises the matcher using synthetic E inputs.
Neither test checks E point totals or derives D.

- `arms.c`: `ENABLE=1` selects the first physical `alternative`; `ENABLE=0`
  selects the second. The forward declaration never supplies anchors. Both
  profiles select the same `shared` definition even when the body-only macro
  expands; `undecided_s` matches independently of its unknown S value.
- `physical.c` has intentional CRLF bytes (preserved by Git). `#line` changes
  presumed coordinates, leading continuations change raw lexed extents, and
  `spliced` has an internal continuation. `<%` / `%>` match on token starts;
  the inclusive raw source range still ends at the second byte of `%>`.
- `headers.c`: macro expansions in the header (a direct type, `ALIAS(int)`,
  an empty replacement, the name `NAME`) do not prevent correspondence,
  because the body braces are written in the file (ADR-022). `NAME`
  corresponds with the Clang name `renamed` (`DEF(generated);` ends with `;`
  so that S sees `NAME` as its own definition). The generated function has no
  written braces and stays `effective_only`.
- `braces.c`: either brace being macro-generated prevents correspondence.
- `split.c`: the AST in either profile sees a definition of `split`, but #12
  cannot determine a unique source boundary. The independent `kept` matches.
- `error.c`: AST analysis fails; every function is `frontend_error` and there
  is no `effective_only` entry, even though the first definition is valid on
  its own.
