# Real frontend correspondence fixtures (#21)

`ast_function_correspondence` (tests/cpp) runs the public profile analysis
(ADR-016) once per profile (`--target=x86_64-unknown-linux-gnu`,
`-DENABLE=0/1`) and checks which source functions correspond to an E
function, which are `not_applicable`, and which E functions are
`effective_only`. It does not check E point totals or derive D. Arm selection,
body macros, header macros, macro names (ADR-022) and generated functions are
proved through the engine and `lcm` in the Rust goldens
(`crates/lcm-cpp-bridge/tests/profile_analysis.rs`,
`crates/lcm-cli/tests/effective_command.rs`).

- `arms.c`: `ENABLE=1` selects the first physical `alternative`; `ENABLE=0`
  selects the second. The forward declaration does not stand for either
  definition. `undecided_s` has unknown S (a statement expression, ADR-018)
  and still corresponds.
- `physical.c` has intentional CRLF bytes (preserved by Git). `#line` changes
  presumed coordinates, leading continuations change raw lexed extents, and
  `spliced` has an internal continuation. `<%` / `%>` match on token starts;
  the inclusive raw source range still ends at the second byte of `%>`.
- `braces.c`: either brace being macro-generated prevents correspondence
  (used by `effective_command.rs` and `sqlite_command.rs`).
- `split.c` (ADR-025 R2): `split` has one `{` and a `}` in each arm, so #12
  finds two source functions, one per (`{`, `}`) pair, and no diagnostic. The
  AST of `ENABLE=1` sees the first, that of `ENABLE=0` the second (their
  braces are the pair's); the other is `not_applicable`. Nothing is
  `effective_only`. The independent `kept` matches.
- `optional_tail.c` (ADR-025 R2, the lwIP `ip4_output_if` form): the `#if
  ENABLE` without `#else` of lines 4-9 closes `out` on line 6 and starts
  `out_opt` on line 7; line 11 closes `out_opt`, or `out` when the arm is not
  taken (the unwritten false side). Three source functions, by their pair:
  `out` (2-6), `out` (2-11) and `out_opt` (7-11), then `kept`. `ENABLE=1`:
  the AST has `out` with the braces of lines 3 and 6 and `out_opt` with those
  of lines 8 and 11, so (2-6), (7-11) and `kept` match, and (2-11) is
  `not_applicable`: it needs the arm unselected, although its head, `{` and `}`
  are all in compiled code. `ENABLE=0`: the AST has `out` with the braces of
  lines 3 and 11, so (2-11) and `kept` match, and (2-6) and (7-11), which need
  the arm, are `not_applicable`. No `unmatched_function` and no
  `effective_only` in either profile.
- `error.c`: AST analysis fails; every function is `frontend_error` and there
  is no `effective_only` entry, even though the first definition is valid on
  its own.
