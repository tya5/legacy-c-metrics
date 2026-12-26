# ADR-036: `lcm gate`

`base/` is analyzed first (snapshot 1), `head/` second (snapshot 2), source only, into
one database, from the root of each directory with the files `funcs.c`,
`legacy/parser.c` and `macros.c`. `lcm.toml` holds the rules and the exceptions.
Every value below is derived by hand from ADR-004 (`S_COMPLEXITY` is 1 plus one for
each `if`; `S_TOTAL` is the sum of the functions of the file), ADR-026 (a macro
definition's `M_PARAMETER_COUNT`; `unknown` for a parameter list that is never
closed, `not_applicable` for an object-like macro) and ADR-036.

Rules: `S_COMPLEXITY` of a function above 3, `S_TOTAL` of a file above 18,
`M_PARAMETER_COUNT` of a macro above 2. Exceptions (all `S_COMPLEXITY`, all in
`legacy/parser.c`): `parse_line` until 2999-12-31 (in force), `old_exc` until
2000-01-01 (expired), `removed_fn` until 2999-12-31 (excuses nothing).

## `funcs.c`

Each function is `int NAME(int x)` with one line `if (x > N) { x++; }` for each `if`.
The head has a comment line above everything, so every function moved down by one.

| Function | base S (lines) | head S (lines) | Absolute | `--base 1` |
|---|---|---|---|---|
| `steady` | 4 (1-7) | 4 (2-8) | violation | `existing`: matched although it moved, 4 is not above 4 |
| `grew` | 5 (9-16) | 6 (10-18) | violation | `worsened` (5 was a violation, 6 > 5) |
| `shrunk` | 6 (18-26) | 4 (20-26) | violation | `existing` (6 was a violation, 4 is not above 6) |
| `fixed` | 5 | 1 (28-31) | none | none |
| `crossed` | 3 (not above 3) | 4 (33-39) | violation | `new` (base was no violation) |

`S_TOTAL` of the file: head 4+6+4+1+4 = 19, a violation of a file (no `source_range`);
base 4+5+6+5+3 = 23, so `existing`.

## `legacy/parser.c`

`parse_line` (4 `if`s, S = 5, lines 1-8) is in both; the head adds `old_exc` (3 `if`s,
S = 4, lines 10-16). `parse_line` is a violation excused by an exception in force
(`existing` under `--base`). `old_exc` is a violation whose exception expired: not
excused, `new` under `--base`, warning `gate_exception_expired`. `removed_fn` matches
nothing: warning `gate_exception_unused`. `S_TOTAL` is 9 (head) and 5 (base).

## `macros.c`

`ZERO` (object-like: `not_applicable`), `TWO(a, b)` (2), `THREE(a, b, c)` (3, line 3,
columns 1-40) and `BROKEN(a, b` (parameter list never closed: `unknown`). `ZERO` is
not counted; `TWO` is checked; `THREE` is a violation (`existing` under `--base`);
`BROKEN` is unchecked.

## Totals

| Rule | checked | unchecked | violations | failing (absolute) | failing (`--base 1`) |
|---|---|---|---|---|---|
| `S_COMPLEXITY` function > 3 | 7 (5 in `funcs.c`, 2 in `parser.c`) | 0 | 6 (`steady`, `grew`, `shrunk`, `crossed`, `parse_line`, `old_exc`) | 5 (all but `parse_line`) | 3 (`grew`, `crossed`, `old_exc`) |
| `S_TOTAL` file > 18 | 3 | 0 | 1 (`funcs.c`) | 1 | 0 |
| `M_PARAMETER_COUNT` macro > 2 | 2 | 1 (`BROKEN`) | 1 (`THREE`) | 1 | 0 |

Both runs exit 30. The violations come in the order of the paths, and in a file by
entity kind (file, function, macro) and ID (the ID is compared as text, so line 10
comes before line 2).

In SARIF a region has only the lines of the `source_range` (`startLine`, `endLine`; no
columns, ADR-036 supplement): `grew` is lines 10-18, `THREE` is line 3. A file has no
region.

## `--format csv` (ADR-038)

`csv_is_the_violations_of_the_absolute_check` is the head's violation list above as a
table (17 columns, no `--base`): eight rows in the same order (`funcs.c`: the file, then
`grew`, `steady`, `shrunk`, `crossed`; `legacy/parser.c`: `parse_line`, `old_exc`;
`macros.c`: `THREE`). `parse_line` carries `exception_reason` and `exception_expires`
(`2999-12-31`); every other row has them empty, and `status` and `base_value` are empty
without `--base`. The file row has no range. With `--base 1` the `status` column is
`existing`, `worsened`, `existing`, `existing`, `new`, `existing`, `new`, `existing` and
the `base_value` column is 23, 5, 4, 6, 3, 5, empty (`old_exc` is not in the base), 3.
The two warnings (`gate_exception_expired` for `old_exc`, `gate_exception_unused` for
`removed_fn`) are on stderr, not in the table.
