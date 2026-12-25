# ADR-030: statements and the statement and expression contributions

The directory is the `--root`. The values below are derived by hand from
ADR-030 and its supplement, not taken from a run.

## Build profiles

| Profile | Entries |
|---|---|
| `p` | `a.c`, `b.c` (`clang -Iinclude -c FILE`) |
| `q` | `b.c` |

Both units include `include/s.h`. Before it, `a.c` defines
`SCALE(v)` as `TWICE(v)` and `STEP(v)` as `v++; v++`; `b.c` defines
`SCALE(v)` as `(v)` and `STEP(v)` as `v++`. So the header functions `scaled`
and `stepped` expand differently in the two units.

## Rules used

- **Statements** (`STATEMENT_COUNT`, E): every non-expression statement
  except `{ }`, `;`, labels, `case` and `default` (the statements they hold
  count); an expression written where a statement goes (directly in `{ }`, or
  the body of `if`/`else`/`for`/`while`/`do`/`switch`/a label) is one
  expression statement. A declaration is 1 however many declarators it has.
  A declaration in a `for` initializer is 1; an expression there is 0.
- **Statement contribution**: the counted statements whose first token is
  spelled in the definition's replacement list.
- **Expression contribution**: the operator expressions whose operator token
  is spelled in the definition's replacement list. Operators and tokens: unary
  and binary operators (the operator), `?:` (`?`), calls (`)`), subscripts
  (`]`), `.`/`->`, casts (`(`), `sizeof`/`_Alignof`. An operator written in a
  macro argument is spelled in the source, not in the list.
- Counted once per function, from the units where the function's E is
  available; units that give one function different numbers make the value
  `translation_unit_dependent`. As for `E_COMPLEXITY`, a function's E values
  agree or not together: the statement count is part of the function's E.

## Functions, `STATEMENT_COUNT`

`a.c`:

| Function | Statements | `p` |
|---|---|---|
| `kinds` | `int total = 0, i;` 1; `for` 1 (its `i = 0` is not a statement); `total += i` 1; `do` 1; `n--` 1; `switch` 1; `case 0:` → `total++` 1, `break` 1; `default:` → `;` 0; `if` 1; `goto done` 1; `else` → `total = -total` 1; `done:` → `return total` 1 | 12 |
| `loops` | `int sum = 0;` 1; `for` 1; `int j = 0` 1; `if` 1; `continue` 1; `sum += j` 1; `while` 1; `sum /= 2` 1; `return` 1 | 9 |
| `guarded` | `CHECK(x)` → `if` 1, `return 1` 1; `CHECK(x > 1)` → 2; `int y = …;` 1; `INC(y);` → `y++` 1; `return` 1 | 7 |
| `odd` | the cast to `int (*)[n]` is variably modified: E is `unresolved_effective_structure` | `unresolved_effective_structure` |

`q` does not build `a.c`: `missing_build_profile`.

`b.c` `g`: `CHECK(y)` → 2; `return TWICE(y);` 1 → `p` 3, `q` 3.

`include/s.h`:

| Function | From `a.c` | From `b.c` | `p` | `q` |
|---|---|---|---|---|
| `scaled` | `return` 1 | `return` 1 | 1 | 1 |
| `stepped` | `v++`, `v++`, `return` = 3 | `v++`, `return` = 2 | `translation_unit_dependent` (its `E_COMPLEXITY` too) | 2 |

## Macro definitions

Statement contributions: only `CHECK` begins statements in its list (`if`,
`return`). `INC(y);` and `STEP(v);` begin with `v`/`y`, spelled where the
argument is written. `CHECK` in `odd` is not counted (E unavailable).

Expression contributions per function:

| Definition | Operators in its list | Where |
|---|---|---|
| `TWICE` | `*` | `guarded` (`TWICE(x + 1)`: the `+` is the source's) 1; `g` 1; `scaled` from `a.c` 1 (through `SCALE`), from `b.c` 0 |
| `INC` | `++` | `guarded` 1 |
| `PICK` | cast `(`, `sizeof`, `->` twice, `]`, `+`, call `)` | `guarded` (`PICK(b, n - 1)`: the `-` is the source's) 7 |
| `COUNT` | `.` | `guarded` 1 |
| `STEP` (`a.c`) | `++` twice | `stepped` from `a.c` 2, from `b.c` 0 (another definition) |
| `STEP` (`b.c`) | `++` | `stepped` from `b.c` 1, from `a.c` 0 |
| `CHECK`, `SCALE`, `UNUSED` | none (`SCALE`'s list holds a call of `TWICE`, not an operator) | 0 |

| Definition | `p` statements | `p` expressions | `q` statements | `q` expressions |
|---|---|---|---|---|
| `a.c` `SCALE` | 0 | 0 | `missing_build_profile` | `missing_build_profile` |
| `a.c` `STEP` | 0 | `translation_unit_dependent` (`stepped`: 2 vs 0) | `missing_build_profile` | `missing_build_profile` |
| `b.c` `SCALE` | 0 | 0 | 0 | 0 |
| `b.c` `STEP` | 0 | `translation_unit_dependent` (`stepped`: 0 vs 1) | 0 | 1 |
| `CHECK` | `guarded` 4 + `g` 2 = 6 | 0 | `g` 2 | 0 |
| `TWICE` | 0 | `translation_unit_dependent` (`scaled`: 1 vs 0) | 0 | `g` 1 + `scaled` 0 = 1 |
| `INC` | 0 | 1 | 0 | 0 |
| `PICK` | 0 | 7 | 0 | 0 |
| `COUNT` | 0 | 1 | 0 | 0 |
| `UNUSED` | 0 | 0 | 0 | 0 |

## `lcm report --group-by file --metric STATEMENT_COUNT`

The sum of the file's functions: `a.c` `p` unknown (`odd`), `q`
`not_applicable` (not built); `b.c` 3 in both; `include/s.h` `p` unknown
(`stepped`), `q` 1 + 2 = 3.

The S rows (no build profile, the macro calls are not expanded; see
`../statements_source/README.md`): `a.c` 25 = `kinds` 12 + `loops` 9 +
`guarded` 3 (`CHECK(x) CHECK(x > 1) int y = TWICE(x + 1);` has no `;` after the
two calls, so with the declaration it is one statement, then `INC(y);` and the
`return`) + `odd` 1 (`CHECK(n)` and the `return` are one statement); `b.c` 1
(`CHECK(y) return TWICE(y);`); `include/s.h` 3 = `scaled` 1 + `stepped` 2
(`STEP(v);`, `return`).
