# ADR-041: `NESTING_DEPTH` and `FUNCTION_COUNT` in E

The directory is the `--root`. Every value below is derived by hand from ADR-041 and
the catalog's depth rule, not taken from a run.

## Build profiles

| Profile | Entries |
|---|---|
| `p` | `a.c`, `b.c`, `c.c`, `d.c` (`clang -Iinclude -c FILE`) |
| `q` | `b.c` (`clang -Iinclude -DWIDE -c b.c`) |

`a.c` and `b.c` include `include/h.h`. `a.c` defines `WIDE` and `PICK(v)` as
`((v) ? 1 : 0)` before it, `b.c` defines `PICK(v)` as `(v)`. `c.c` includes a header
that does not exist (`missing_header`). `d.c` has no function.

## `NESTING_DEPTH`

The depth of a control statement (`if`, `switch`, `while`, `do`, `for`) is one more
than the number of control statements around it in the expanded AST; an `else if` has
the depth of its `if`. A function's value is the greatest depth, 0 without one.

| Function | S | E (`p`) | Why |
|---|---|---|---|
| `a.c` `hidden` | 1 | 2 | `EACH(i, n) { … }` is a macro call followed by a block: S reads the block as a compound statement that adds no depth (ADR-018 supplement), so its `if` is 1. Expanded, `EACH` is a `for` (1) and the `if` is in its body (2). |
| `a.c` `chain` | 2 | 2 | `if` 1, `else if` 1 (same depth), the `while` in its body 2. |
| `a.c` `inner` | – | 2 | `while` 1; the `if` in the statement expression of its condition is one deeper than the `while`, as deep as its body (ADR-019 supplement): 2. (S is not asserted.) |
| `a.c` `flat` | 0 | 0 | No control statement. |
| `b.c` `base`, `extra` | 0 | 0 (`extra` only in `q`) | |
| `include/h.h` `widened`, `shared` | 0 | 0 | |
| `include/h.h` `twisted` | 0 | `p`: `translation_unit_dependent`; `q`: 0 | `?:` is not a control statement, but in `p` the two units give it different `E_COMPLEXITY` (2 in `a.c`, 1 in `b.c`), so its E is unknown (ADR-024), the depth with it. |

## `FUNCTION_COUNT` (file)

S counts every definition the scan finds, in every arm. E counts, per profile, the
functions the profile is known to compile (`E_COMPLEXITY` available or
`unresolved_effective_structure`); a function whose E is `unmatched_function` or
`translation_unit_dependent` leaves the count unknown for that reason; an error that
withheld the profile's E withholds the count for the same reason. A profile in which
no unit is or reads the file gives `not_available` / `missing_build_profile`, as every per-profile value of such a file.

| File | S | E `p` | E `q` |
|---|---|---|---|
| `a.c` | 4 | 4 | `missing_build_profile` (`q` neither compiles nor reads it) |
| `b.c` | 2 | 1 (`extra` is in an arm `p` skips) | 2 |
| `c.c` | 1 | `not_available` / `missing_header` | `missing_build_profile` |
| `d.c` | 0 | 0 | `missing_build_profile` |
| `include/h.h` | 3 | `unknown` / `translation_unit_dependent` (`twisted`) | 3 (`widened` too: `-DWIDE`) |

`lcm report --group-by file --metric FUNCTION_COUNT` gives the same numbers (one row
per file for S and one per profile). A `missing_build_profile` value is outside the
target set (ADR-021), so that row's sum is null and it is `not_applicable`. Where the value is available it is
the number of that profile's function rows whose `E_COMPLEXITY` is not
`not_applicable`.
