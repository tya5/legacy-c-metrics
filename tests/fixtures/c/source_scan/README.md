# Source scan fixtures (ADR-018)

Hand-derived expectations for the S scan that proves only the structure
LCM-BC-v1 counts (ADR-004, ADR-018): control keywords with their headers and
bodies, `case`/`default` of a switch, `?`, `&&`/`||`, `return` and nesting.
Every other statement is an opaque token run up to its `;` (or a balanced
`{}`/`()` group), whose `?`, `&&`, `||` and `return` still count; `&&label`
(a GNU label address) does not. The table is
`crates/lcm-cli/tests/source_metrics.rs`; nothing here is tool output.
Columns: **S** = 1 + B + L + C, **N** nesting, **R** returns, **P**
parameters, LOC = inclusive lines of the function.

The first seven files are the V0 repros (lwIP / FreeRTOS-Kernel) that were
`unproven_source_structure` before ADR-018. Each function is a plain
`return`-only body around the opaque construct, so B = L = C = N = 0, S = 1,
R = 1.

| file | function | opaque construct | LOC | P |
|---|---|---|---|---|
| asm_plain.c | `f` | `asm("nop");` | 4 | 0 |
| decl_typedef.c | `f` | `size_t i;` (typedef-name declaration) | 5 | 0 |
| array_decl.c | `f` | `char buffer[80];` | 4 | 0 |
| sizeof_struct_plain.c | `f` | `sizeof(struct s)` after a struct definition | 3 | 0 |
| cast_struct.c | `f` | `g((struct s *)p);` | 4 | 1 |
| cast_typedef_only.c | `f` | `g((unsigned_t *)p);` | 4 | 1 |
| state_limit_struct.c | `f` | after a struct with seven independent `#if` members | 3 | 0 |

`state_limit_struct.c`: the seven `#if A1`..`#if A7` members used to make
2^7 > 64 distinct states outside any function, which lost every later
function. The struct has no function body, so nothing is forked and `f` (lines
24–26) is found with S = 1. Directives: 14 (`#if`/`#endif` x 7) over 26 SLOC.

## opaque_counts.c

`opaque` (lines 1–11, P = 3). Counted points: line 2 `a && b` (C) and `?` (B);
line 3 `||` (C); line 6 `if` (B); line 9 `?` inside the parenthesized group
(B). Line 5 `&&done` follows `=`, so it is a label address, not C; line 4 is an
`__asm` statement whose `:` separators are not ternaries; line 7
`sizeof(struct s) && b` is a binary `&&` (C) because the group is a
`sizeof` operand. B = 3, L = 0, C = 3, S = 7, N = 1 (the `if`), R = 1.

## macro_body.c

`macro_body` (lines 1–4): the body of `if (x)` is `FOO(x)` with no `;`, then
`else`. The body cannot be delimited (an opaque run met `else`), so S and its
terms are `unproven_source_structure`; its LOC 4 and P 1 stay available.
`after` (lines 5–7) is found anyway: B = 1 (`?`), S = 2, N = 0, R = 1, P = 1,
LOC 3. File: 2 functions, S_TOTAL/S_MAX/S_AVERAGE unknown, MAX LOC 4, AVG LOC
3.5.

## control_in_run.c

A control keyword inside an opaque run would be neither counted nor
delimited, so counting only `?`/`&&`/`||` there would undercount S. The
function is unknown instead. `control_in_call` (lines 1–4: `if` inside a
macro argument) and `control_in_group` (lines 5–8: `while` inside a macro
argument of a declaration) are `unproven_source_structure`, P = 1 each, LOC
4 each; `kept` is S = 1, R = 1, P = 1, LOC 1. File: 3 functions, S aggregates
unknown, MAX LOC 4, AVG LOC 3.
