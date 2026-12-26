# CONTINUATION_COUNT and M_CONTINUATION_CONTRIBUTION (ADR-043)

`k.c`, two profiles: `p` is `clang -c k.c`, `q` is `clang -DA -c k.c`. The
values are derived by hand from ADR-043, not taken from a run.

A function counts the `return`, `break`, `continue` and `goto` statements of
its body (a computed `goto *e` is one). S reads the written tokens: each arm
once, and macro bodies are not seen. E reads the expanded AST of a profile,
so a statement that a macro produces counts, even one of a loop that the macro
closes itself. A macro definition's `M_CONTINUATION_CONTRIBUTION` is the number
of those statements, among the ones E counts, whose keyword is spelled in its
replacement list.

| function | S | E `p` | E `q` | derivation |
|---|---|---|---|---|
| `arms` | 2 | 1 | 1 | `return x;` in `#if A`, `return 0;` in `#else`: S reads both arms; a profile reads one |
| `jumps` | 4 | 4 | 4 | `break`, `continue`, `goto out`, `return x` |
| `hidden` | 1 | 3 | 3 | S: `return x;` (`CHECK(x);` and `FAIL(done);` are calls). E: the `return -1` of `CHECK`, the `goto` of `FAIL`, `return x` |
| `loops` | 1 | 2 | 2 | S: `return n;`. E: the `break` that `SKIP_NEG` writes inside its own `do … while (0)`, and `return n` |
| `computed` | 3 | 3 | 3 | `goto *target`, `return 1`, `return 2` |
| `stmtexpr` | unknown (`unproven_source_structure`, the scan does not follow the statement expression) | 2 | 2 | E: the `return 5` inside `({ … })` and `return y` |
| `arm_macro` | 1 | 1 | 2 | S: `return x;` (`CHECK(x);` is a call). In `q` the `#if A` arm holds `CHECK(x);`, whose `return -1` counts |
| `incr` | 1 | 1 | 1 | `return PLAIN(x);`: the keyword is written in the function |

| macro | `p` | `q` | derivation |
|---|---|---|---|
| `CHECK` | 1 | 2 | its `return` in `hidden` (both profiles); in `arm_macro` too in `q` |
| `FAIL` | 1 | 1 | its `goto` in `hidden` |
| `SKIP_NEG` | 1 | 1 | its `break` in `loops` (counted although the loop is the macro's own) |
| `PLAIN` | 0 | 0 | used in `incr`, no keyword in its list |
