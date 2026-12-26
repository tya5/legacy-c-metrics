# Source metrics fixtures

Hand-derived expectations for the source-only function and file metrics of
`docs/metric-catalog.md` (§3, §4, §5, §6) and ADR-001/004/006. Counting is over
unexpanded written tokens: every `#if` arm is counted once (ADR-001), `else`,
jumps, the `do` tail and `switch` itself add nothing to S (ADR-004). The table
is `crates/lcm-cli/tests/source_metrics.rs`; nothing here is tool output.

Terms per function: **S** = 1 + **B** (if + switch `case`/`default` labels +
`?:`) + **L** (`while`/`do`/`for`) + **C** (`&&`, `||`). **N** is NESTING_DEPTH:
a control structure directly in the body is 1, a structure in the body of a
control structure is one more, an `else if` has the depth of the `if` it
continues, 0 without control structures. **R** is `return` statements, **P**
is PARAMETER_COUNT (`(void)` and `()` are 0, `...` is not counted, commas
inside a parameter's own parentheses or brackets do not separate parameters).
FUNCTION_LOC is the inclusive line count of the function's range.

## control.c

| function (lines) | B | L | C | S | N | R | P | LOC |
|---|---|---|---|---|---|---|---|---|
| `nest` (1–23) | 5 | 3 | 0 | 9 | 3 | 2 | 2 | 23 |
| `elseif_chain` (25–27) | 3 | 0 | 0 | 4 | 1 | 4 | 1 | 3 |
| `else_block` (29–32) | 2 | 0 | 0 | 3 | 2 | 3 | 1 | 4 |
| `flat` (34) | 0 | 0 | 0 | 1 | 0 | 0 | 0 | 1 |

- `nest`: B = `if (x)`, `else if (y)`, `if (y)` + `case 1`, `default` = 5;
  L = `for`, `while`, `do` = 3 (the `while (y < 3)` is the do tail). Depths:
  `if (x)` 1, `for` 2, `while` 3; `else if (y)` 1 (same as the first `if`),
  `switch` 2, inner `if` 3; the `do` in the final `else` body 2. Maximum 3.
  R = `return 1`, `return 0`.
- `elseif_chain`: three `if` tokens in one chain, all depth 1; R = 4.
- `else_block`: the `if` in a plain `else` block is inside that body: depth 2.
- File: FUNCTION_COUNT 4; S_TOTAL 9+4+3+1 = 17; S_MAX 9; S_AVERAGE 17/4 =
  4.25; MAX_FUNCTION_LOC 23; AVG_FUNCTION_LOC (23+3+4+1)/4 = 7.75. Lines 24,
  28, 33 are blank, so SLOC = 34 − 3 = 31; no directives: PP_DIRECTIVE_DENSITY
  0/31 = 0.0.

## conditions.c

| function (lines) | B | L | C | S | N | R | P | LOC |
|---|---|---|---|---|---|---|---|---|
| `cond` (1–9) | 3 | 1 | 5 | 10 | 1 | 2 | 3 | 9 |
| `sw` (11–17) | 3 | 0 | 0 | 4 | 1 | 2 | 1 | 7 |

- `cond`: B = `if` + two `?:` = 3; L = `while`; C = `&&`,`||` (line 2), `||`,
  `&&` (line 5), `&&` (line 8) = 5. A `?:` adds no depth.
- `sw`: B = `case 1`, `case 2`, `default` = 3; `switch` is depth 1.
- File: 2 functions; S_TOTAL 14; S_MAX 10; S_AVERAGE 7.0; MAX_FUNCTION_LOC 9;
  AVG_FUNCTION_LOC (9+7)/2 = 8.0; SLOC 16 (line 10 is blank); density 0/16.

## params.c

One-line functions `return`ing once, no control structure: S = 1, N = 0,
R = 1, LOC = 1. P: `p_void(void)` 0, `p_empty()` 0, `p_named(int a, char *b)`
2, `p_unnamed(int, char *)` 2, `p_variadic(const char *fmt, ...)` 1,
`p_fnptr(int (*cb)(int, int), int n)` 2, `p_array(int a[2], int b[])` 2.
File: 7 functions; S_TOTAL 7; S_MAX 1; S_AVERAGE 1.0; MAX/AVG_FUNCTION_LOC
1/1.0; SLOC 7; density 0/7.

## arms.c

`arms` (lines 1–15) has different bodies in the two arms of `#if TARGET_A`.
Arm A: `if` (B), `while` (L), depths 1 and 2. Arm B: `for` (L), `switch`,
`case 1`, `if`, `default` (B = 3), depths 1, 2, 3. Both arms are counted
(ADR-001): B = 1 + 3 = 4, L = 2, S = 7; N = max(2, 3) = 3 (not a sum). R =
`return 1` (arm B) and the shared `return 0` = 2; P = 2; LOC 15.
File: 1 function, S_TOTAL = S_MAX = 7, S_AVERAGE 7.0, MAX/AVG_FUNCTION_LOC
15/15.0. Directives `#if`, `#else`, `#endif` = 3, SLOC = 15 (every line has a
code token): density 3/15 = 0.2.

## zero_functions.c

No function: FUNCTION_COUNT 0 and S_TOTAL 0 (a sum and a count of nothing);
S_MAX, S_AVERAGE, MAX_FUNCTION_LOC, AVG_FUNCTION_LOC are `null`,
`not_applicable` (ADR-004 empty set). Directives: `#include`, and `#define`
with its continued line counted once = 2; SLOC = 4 (the continuation line holds
tokens); density 2/4 = 0.5.

## comment_only.c

SLOC 0 and no directives: PP_DIRECTIVE_DENSITY has numerator 0, denominator 0,
value `null`, `not_applicable` (ADR-004 zero denominator). No functions.

## Unknown propagation: ../source_complexity/unknown.c

Nine functions (ranges in that README); the first eight have an unproven S
(`unproven_source_structure`), `kept` is S 1. Their B/L/C/N/R are unknown with
the same reason; `kept` is 0/0/0, N 0, R 0, P 0. P is available for all
(declarators are proven): `varying_while`..`incomplete_do` have one parameter
except `typedef_cast` (0); `kept(void)` 0. FUNCTION_COUNT 9. S_TOTAL, S_MAX,
S_AVERAGE are unknown with `unproven_source_structure` (an unproven input is
not skipped). FUNCTION_LOC is 7, 11, 9, 1, 1, 1, 1, 1, 1: MAX 11, AVG
33/9. Lines 8, 20, 30 are blank: SLOC 33. Directives: lines 2, 4 (2);
10, 12, 14, 15, 17 (5); 22, 24, 26 (3) = 10: density 10/33.

## `lcm report` of `PP_DIRECTIVE_DENSITY` (ADR-040)

`a_ratio_group_is_recomputed_from_the_sums_not_averaged` groups `arms.c` (3/15),
`comment_only.c` (0/0: not applicable, out of the set), `control.c` (0/31) and
`zero_functions.c` (2/4). The repository's ratio is the sums over the sums:
(3 + 0 + 2) / (15 + 31 + 4) = 5/50 = 0.1, with `entity_count` 3, `excluded_count` 1,
`numerator_sum` 5 and `denominator_sum` 50. The mean of the ratios, (0.2 + 0 + 0.5) / 3,
would be 0.2333… and is not used. By file the ratios are 0.2, null (`not_applicable`,
sums 0 and 0), 0.0 and 0.5.
