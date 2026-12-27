# ADR-058: the translation-unit view of header functions

The directory is the `--root`. One profile `p` compiles `a.c`, `b.c` and `c.c`
(`clang -c <file>`). `a.c` defines `WIDE 1` and `b.c` defines `WIDE 0`; both include
`shared.h`. `c.c` includes nothing. Every value below is derived by hand from ADR-002
(`LCM-BC-v1`: the base point 1, one point per `if` and `while`), ADR-024 and ADR-058,
not taken from a run.

## Functions

The guard `#ifndef SHARED_H` is the file's controlling macro, not a conditional arm
(ADR-002), so only the `if` inside `#if WIDE` counts in `E_CONDITIONAL_ACTIVE_COUNT`.

| Function | S | E in `a.c` | E in `b.c` | Profile `p` (file view) | `translation_units` | `translation_unit_values` |
|---|---|---|---|---|---|---|
| `shared.h` `varies` | 1 + 2 `if` = 3 | 3 (conditional 1), D 0 | 2 (conditional 0), D −1 | `unknown/translation_unit_dependent` | `a.c`, `b.c` | `a.c`: E 3, D 0; `b.c`: E 2, D −1 |
| `shared.h` `same` | 1 + `if` = 2 | 2, D 0 | 2, D 0 | E 2, D 0 | `a.c`, `b.c` | none (the units agree) |
| `a.c` `a` | 2 | 2, D 0 | – | E 2 | `a.c` | none |
| `b.c` `b` | 1 | – | 1, D 0 | E 1 | `b.c` | none |
| `c.c` `c` | 1 + `while` = 2 | – | – | E 2 (in `c.c`), D 0 | `c.c` | none |

## `lcm report --group-by translation-unit`

A group is one unit of `p` with the functions it compiled, each as that unit sees it.
`c.c` does not read `shared.h`, so `varies` and `same` are not in its group.

| Group | Functions (`E_COMPLEXITY`) | sum | min | max | `entity_count` | `D_COMPLEXITY` sum, min |
|---|---|---|---|---|---|---|
| `a.c` | `a` 2, `varies` 3, `same` 2 | 7 | 2 | 3 | 3 | 0, 0 |
| `b.c` | `b` 1, `varies` 2, `same` 2 | 5 | 1 | 2 | 3 | −1, −1 |
| `c.c` | `c` 2 | 2 | 2 | 2 | 1 | 0, 0 |

`E_CONDITIONAL_ACTIVE_COUNT` sum: `a.c` 1 (`varies`), `b.c` 0, `c.c` 0.

Not aggregated by unit (`unsupported_aggregation`): `S_COMPLEXITY` (scope S),
`PP_ACTIVE_BRANCH_COUNT` (a header function's value counts the arms of every unit), and
every metric of a snapshot analyzed without a build profile.
