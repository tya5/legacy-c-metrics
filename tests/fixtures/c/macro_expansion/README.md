# ADR-029: expansion tokens, nesting, ratio and control contribution

The directory is the `--root`. The values below are derived by hand from
ADR-029 and its supplement (2026-12-26), not taken from a run.

## Build profiles

| Profile | Entries |
|---|---|
| `p` | `a.c`, `b.c` (`clang -Iinclude -c FILE`) |
| `q` | `b.c` |

`a.c` defines `BASE` as `4`, `b.c` as `(1 + 3)`; both include
`include/m.h`. `a.c` alone includes `include/e.h`, whose empty `NOTHING`
lies between definitions with replacement lists: the test that a call is
inside a replacement list must still find `ADD` in `WRAP`'s list (an empty
list has no extent to order the definitions by).

## Rules used

- A **source call** of a definition: an expansion whose name token is written
  in an analyzed file, outside every `#define` replacement list and outside
  `#if`/`#elif` expressions. Calls in a macro's arguments count. One value per
  written position; two expansions of one position that differ make the three
  expansion values `unknown/translation_unit_dependent`.
- **Tokens** (`M_EXPANSION_TOKENS`): the final tokens (those the parser
  receives) whose expansion chain contains the call. `#x` is 1 token, `a##b`
  is 1 token. An argument used twice puts its tokens in the output twice.
- **Written** (ratio denominator): 1 for an object-like call; for a
  function-like call 1 (name) + 2 (parentheses) + the arguments' unexpanded
  tokens + the commas written.
- **Depth** (`M_EXPANSION_DEPTH`): the call is 1; an expansion during it
  (rescan of its replacement, or pre-expansion of its arguments) is one level
  deeper; the maximum over the source calls.
- No source call: tokens 0, depth 0, ratio null (`not_applicable`).
- `M_CONTROL_CONTRIBUTION`: the `MACRO_TRACE_COVERAGE` numerator, the E points
  spelled in the definition's replacement list.

## Source calls, profile `p`

`a.c`:

| Line | Text | Call | Tokens | Written | Depth |
|---|---|---|---|---|---|
| 4 | `#if LEVEL > 1 && ONE` | `LEVEL`, `ONE` | in `#if`: not source calls | | |
| 5 | `int leveled = ONE;` | `ONE` | 1 (`1`) | 1 | 1 |
| 8 | `EMPTY int a = ADD(ONE, 2);` | `EMPTY` | 0 | 1 | 1 |
| | | `ADD` | 9 (`( ( 1 ) + ( 2 ) )`) | 6 (`ADD ( ONE , 2 )`) | 2 (`ONE` pre-expanded) |
| | | `ONE` (argument) | 1 | 1 | 1 |
| 9 | `STR(hello world)` | `STR` | 1 (`"hello world"`) | 5 | 1 |
| 10 | `int CAT(var, 1) = 0;` | `CAT` | 1 (`var1`) | 6 | 1 |
| 11 | `int CAT(ONE, 2) = 0;` | `CAT` | 1 (`ONE2`) | 6 | 1 |
| | | `ONE` | pasted, never expanded: no call | | |
| 12 | `STR(ONE)` | `STR` | 1 (`"ONE"`) | 4 | 1 |
| | | `ONE` | stringized, never expanded: no call | | |
| 13 | `{PAIR(ONE)}` | `PAIR` | 3 (`1 , 1`) | 4 | 2 |
| | | `ONE` (argument) | 2 (`1` twice: `x, x`) | 1 | 1 |
| 14 | `int c = B;` | `B` | 1 (`1`) | 1 | 2 (`ONE` in its replacement) |
| 15 | `NEG(NEG(ONE))` | outer `NEG` | 11 (`( - ( ( - ( 1 ) ) ) )`) | 7 | 3 |
| | | inner `NEG` (argument) | 6 (`( - ( 1 ) )`) | 4 | 2 |
| | | `ONE` (argument) | 1 | 1 | 1 |
| 16 | `APPLY(ID)` | `APPLY` | 5 (`1 + ( 2 )`) | 4 | 2 |
| | | `ID` (argument, expanded twice by the rescan) | 1 (`ID(1)`), 3 (`ID((2))`) | 4, 6 | 1, 1 |
| 19 | `CHECK(x)` in `f` | `CHECK` | 7 (`if ( x ) return 1 ;`) | 4 | 1 |
| `m.h` 17 | `int size_of_base = SIZE;` (from `a.c`) | `SIZE` | 5 (`( 4 * 2 )`) | 1 | 2 |
| 25 | `TEST(x)` in `h` | `TEST` | 7 (`if ( x ) return 2 ;`) | 4 | 1 |
| 26 | `return WRAP(x);` | `WRAP` | 9 (`( ( x ) + ( 1 ) )`) | 4 | 2 (`ADD` in its replacement) |

`ONE` in `B`'s replacement list (`m.h` line 10), `BASE` in `SIZE`'s and
`ADD` in `WRAP`'s (`e.h` line 2) are not source calls (they count only for `M_REFERENCE_COUNT`).

`b.c`:

| Line | Text | Call | Tokens | Written | Depth |
|---|---|---|---|---|---|
| 5 | `CHECK(y)` | `CHECK` | 7 | 4 | 1 |
| 6 | `CHECK(y + 1)` | `CHECK` | 9 (`if ( y + 1 ) return 1 ;`) | 6 | 1 |
| 7 | `return ONE;` | `ONE` | 1 | 1 | 1 |
| `m.h` 17 | `int size_of_base = SIZE;` (from `b.c`) | `SIZE` | 9 (`( ( 1 + 3 ) * 2 )`) | 1 | 2 |

## Values

| Definition | `p` tokens | `p` ratio | `p` depth | `q` tokens | `q` ratio | `q` depth |
|---|---|---|---|---|---|---|
| `ONE` | 1+1+2+1+1 = 6 | 6/5 | 1 | 1 | 1/1 | 1 |
| `ADD` | 9 | 9/6 | 2 | 0 | null | 0 |
| `EMPTY` | 0 | 0/1 | 1 | 0 | null | 0 |
| `STR` | 1+1 = 2 | 2/(5+4) | 1 | 0 | null | 0 |
| `CAT` | 1+1 = 2 | 2/(6+6) | 1 | 0 | null | 0 |
| `PAIR` | 3 | 3/4 | 2 | 0 | null | 0 |
| `NEG` | 11+6 = 17 | 17/(7+4) | 3 | 0 | null | 0 |
| `B` | 1 | 1/1 | 2 | 0 | null | 0 |
| `LEVEL` (only in `#if`) | 0 | null | 0 | 0 | null | 0 |
| `UNUSED`, `M_H` | 0 | null | 0 | 0 | null | 0 |
| `CHECK` | 7+7+9 = 23 | 23/(4+4+6) | 1 | 7+9 = 16 | 16/10 | 1 |
| `SIZE` | 5 in `a.c`, 9 in `b.c` at one position: `translation_unit_dependent` | | | 9 | 9/1 | 2 |
| `ID` | 1 and 3 at one position: `translation_unit_dependent` | | | 0 | null | 0 |
| `APPLY` | 5 | 5/4 | 2 | 0 | null | 0 |
| `TEST` | 7 | 7/4 | 1 | `missing_build_profile` | | |
| `WRAP` | 9 | 9/4 | 2 | `missing_build_profile` | | |
| `NOTHING`, `LAST` | 0 | null | 0 | `missing_build_profile` | | |
| `BASE` (`a.c`, `b.c`) | 0 | null | 0 | `a.c`: `missing_build_profile`; `b.c`: 0 | null | 0 |

`M_CONTROL_CONTRIBUTION`: the only E points spelled in a replacement list are
the `if` of `CHECK` (one in `f`, two in `g`) and the `if` of `TEST` (one in
`h`): `CHECK` `p` 3, `q` 2 (`g` only), `TEST` `p` 1, equal to the
`MACRO_TRACE_COVERAGE` numerators 3/3, 2/2 and 1/1. Every other definition
has 0 (coverage null). `a.c`'s `BASE` and the definitions of `e.h` are
`missing_build_profile` in `q`.

## Report aggregation (ADR-031)

Derived by hand for `crates/lcm-cli/tests/report_macros.rs` (`lcm report`
over profiles `p` and `q`). Definitions by defining file, in source order
(21 in all):

| File | Definitions |
|---|---|
| `a.c`, `b.c` | `BASE` |
| `include/e.h` | `TEST`, `WRAP`, `NOTHING`, `LAST` |
| `include/m.h` | `M_H`, `ONE`, `ADD`, `EMPTY`, `STR`, `CAT`, `PAIR`, `NEG`, `B`, `LEVEL`, `UNUSED`, `CHECK`, `SIZE`, `ID`, `APPLY` |

The values of the table above give, per defining file (`M_EXPANSION_TOKENS`,
macro distribution: sum, min, max, mean over the definitions' values):

- `e.h`, `p`: 7, 9, 0, 0 → sum 16, min 0, max 9, mean 4, 4 values. `q`: the
  four are `missing_build_profile`, the target set is empty (`not_applicable`).
- `m.h`, `p`: `SIZE` and `ID` are `unknown/translation_unit_dependent`, so the
  group is unavailable (13 measured, 2 unknown). `q`: `ONE` 1, `CHECK` 16,
  `SIZE` 9, the other twelve 0 → sum 26, min 0, max 16, mean 26/15.
- Directory `include`, `p`: unavailable (17 measured, 2 unknown); `q`: as `m.h`
  (15 measured, 4 excluded).
- Repository, `p`: unavailable (19 measured, 2 unknown). `q`: `a.c`'s `BASE`
  and the four of `e.h` are excluded (5); sum 26, min 0, max 16, mean 26/16
  over 16 values.

`M_EXPANSION_DEPTH` (extrema: the maximum): `e.h` `p` 1, 2, 0, 0 → max 2, min 0;
`m.h` `q` `ONE` 1, `CHECK` 1, `SIZE` 2, the rest 0 → max 2; repository `q` max 2
over 16; `p` unavailable as for the tokens.

`M_CONTROL_CONTRIBUTION` (sum): `e.h` `p` 1 (`TEST`); `m.h` `p` 3 and `q` 2
(`CHECK`); repository `p` 4 over 21 values, `q` 2 over 16.

`M_REFERENCE_COUNT` (sum): the written positions that expand a definition,
including those in replacement lists and `#if` expressions. `p`: `ONE` 7
(`a.c` lines 4, 5, 8, 13, 15, `m.h` line 10, `b.c` line 7), `ADD` 2 (`a.c`
line 8, `e.h` line 2), `EMPTY` 1, `STR` 2, `CAT` 2, `PAIR` 1, `NEG` 2, `B` 1,
`LEVEL` 1, `CHECK` 3, `SIZE` 1, `ID` 1, `APPLY` 1, `M_H` and `UNUSED` 0, so
`m.h` 25; `e.h`'s `TEST` and `WRAP` 1 each, so 2; the two `BASE` 1 each (`m.h`
line 14); repository 29. `q` (`b.c` only): `ONE` 1, `CHECK` 2, `SIZE` 1 → `m.h`
4; `b.c`'s `BASE` 1; repository 5.

`M_PARAMETER_COUNT` (macro distribution; one row for both profiles, object-like
definitions are `not_applicable`): `ADD` 2, `CAT` 2, `STR`, `PAIR`, `NEG`,
`CHECK`, `ID`, `APPLY` 1 each → `m.h` sum 10 over 8 (min 1, max 2, mean 1.25);
`TEST` and `WRAP` 1 each → `e.h` sum 2 over 2; repository sum 12 over 10 (mean
1.2), 11 excluded.

`M_UNRESOLVED_EXPANSION_COUNT` has values on the four files and on the
definitions; the file, directory and repository groups use the files' values
only: repository `p` 4 values, `q` 2 values (and 2 excluded), all 0.

Ratios in `lcm report` (ADR-040: the sum of the numerators over the sum of the
denominators). `M_SOURCE_EXPANSION_RATIO`, repository `q`: the definitions with a ratio are
`ONE` 1/1, `CHECK` 16/10 and `SIZE` 9/1, so 26/12 over 3 values (18 excluded); the mean
of the three ratios, about 3.87, is not used. File `include/e.h`, `p`: `TEST` 7/4 and
`WRAP` 9/4, so 16/8 = 2.0 over 2. `MACRO_TRACE_COVERAGE` of `CHECK`: 3/3 (`p`), 2/2 (`q`).
