# Function-level P fixture

Hand-derived expectations for the function-level P metrics of
`docs/metric-catalog.md` §6 (ADR-004): P_COMPLEXITY, PP_BRANCH_COUNT,
PP_ELIF_COUNT and PP_DEPTH are also output per function, computed only from the
conditional directives inside the function's physical range (declaration start
to the closing `}`). The table is `crates/lcm-cli/tests/function_p_metrics.rs`;
nothing here is tool output.

Per function: **B** = `#if`/`#ifdef`/`#ifndef` inside the range, **E** =
`#elif` inside the range, **O** = `&&`/`||` in the `#if`/`#elif` expressions
inside the range, P_COMPLEXITY = 1 + B + E + O. PP_DEPTH is the deepest nesting
of groups that *start* inside the range; a group opened outside is not counted.
`#else`, `#endif` and `#ifdef`/`#ifndef` names add nothing but structure.

## directives.c

| function (lines) | B | E | O | P_COMPLEXITY | PP_DEPTH |
|---|---|---|---|---|---|
| `mixed` (1–17) | 2 | 2 | 2 | 7 | 2 |
| `plain` (19) | 0 | 0 | 0 | 1 | 0 |
| `wrapped` (22–28) | 1 | 0 | 0 | 2 | 1 |
| `inside` (29) | 0 | 0 | 0 | 1 | 0 |
| `edge` (34) | 0 | 0 | 0 | 1 | 0 |
| `sequential` (38–46) | 2 | 0 | 1 | 4 | 1 |

- `mixed` (a): B = `#if` (line 2) and the nested `#ifdef C` (4); E = `#elif`
  (6, belongs to the nested group) and `#elif X` (11, belongs to the outer
  group); O = `&&` (2) and `||` (6). `#else`s (8, 13) add nothing. Depth: `#if`
  1, `#ifdef` inside it 2.
- `plain` (c): no directive in range, so 1 and zeros.
- `wrapped` (b): the `#if OUTER` (21) opens outside the range and is not
  counted; the `#ifndef Q` (23) is B = 1, depth 1. `inside` (b) is wholly in
  the `#if OUTER` group and has no directive of its own.
- `edge` (d): `#ifdef BEFORE`/`#endif` end on the line before the declaration
  and `#ifdef AFTER`/`#endif` start on the line after the closing brace; none
  is inside the range.
- `sequential`: two consecutive groups are not nested, so depth is the maximum
  (1), not the sum; `||` in `#if B || C` is O = 1.

File level is unchanged and counts every directive: B = 8 (`#if` 2, `#ifdef` 4,
`#if OUTER` 21, `#ifndef` 23, `#ifdef BEFORE` 32, `#ifdef AFTER` 35, `#if A`
39, `#if B || C` 42), E = 2, O = 3 (`&&`, `||`, `||`), so P_COMPLEXITY =
1 + 8 + 2 + 3 = 14; PP_DEPTH = 2 (`mixed`'s nested group, and `#if OUTER` with
`#ifndef Q`).
