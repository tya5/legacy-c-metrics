# ADR-033: `lcm compare`

Two roots, `base/` and `head/`, analyzed one after the other into one database
(snapshot 1 is `base`, snapshot 2 is `head`), source only. `profile/` is one
file analyzed with build profiles. The values are derived by hand from ADR-004
(`S_COMPLEXITY` is 1 plus one for each branch or loop) and ADR-033, not taken
from a run. A function ID is `["PATH",[line,column],"declaration",[],[[line,column],
[line,column]]]` of the function's start and of its body's `{` and `}` (ADR-025).

## Source only, `--metric S_COMPLEXITY`

| File | base | head | Rows |
|---|---|---|---|
| `keep.c` | `steady`: 1 `if` → 2 | same bytes | none (unchanged) |
| `edit.c` | `grow`: one `if` → 2 | a second `if` → 3 | `modified`, delta +1; the `}` moved from line 4 to 5, so the IDs differ: `base_entity_id` and `base_source_range` 1–4, and no `moved` (the head is where it was) |
| `gone.c` | `old`: 1 | no such file | `removed` |
| `new.c` | no such file | `fresh`: one `if` → 2 | `added` |
| `move.c` | `helper(int x)` at line 1: 1 | a comment line above, and two definitions in the arms of an `#ifdef`: `long helper(int x)` at line 3 and `helper(int x, int y)` at line 7 (value 1 each) | `removed` (line 1 ID) and two `added` (line 3 and line 7 IDs), all `ambiguous`: the removed one has both added ones as candidates, each added one the removed one. The signatures differ and the name is not unique on the head side, so nothing is matched (ADR-120) |
| `status.c` | `settle` is `do ++x;` without its `while`: `unknown/unproven_source_structure` | `do ++x; while (x);` → 2 (one loop) | `availability_changed`, delta null |

The rows come in the order of the paths (`edit.c`, `gone.c`, `move.c`, `new.c`,
`status.c`); in `move.c` the IDs come in the order of their lines. The ID of a definition
in an arm has the position of its `#ifdef` or `#else` as its condition path.

With no `--metric`, `keep.c` has no row at all: no value of it changed.

## Build profiles, `profile/x.c`, `--metric E_COMPLEXITY`

`f` has two `if`s, one of them under `#ifdef WIDE`.

| | profile `p` | profile `q` |
|---|---|---|
| base | no `-DWIDE`: E = 2 | none |
| head | `-DWIDE`: E = 3 | no `-DWIDE`: E = 2 |

Rows: `p` is `modified` (2 → 3, delta +1); `q` is `added` (head 2, base null),
since the profile exists only on the head side.

## Versions

Editing the database after the analysis: the head's `S_COMPLEXITY` values get the
formula version `LCM-BC-v2` (base `LCM-BC-v1`), or the base snapshot gets the
schema version 10 (the head has the current one). Without `--allow-incompatible` that is exit 32; a
metric whose version is the same on both sides (`FUNCTION_LOC`) is compared.

## `--format csv` (ADR-038)

`csv_is_the_rows_of_the_json_as_a_table` (`--metric S_COMPLEXITY`, source only) is the
table of the first section: a header and the seven rows, 29 columns. The source range
columns hold the head's range (the base's for `removed`), the base side is empty for
`added` and the head side for `removed`; `ambiguous`, `candidates` (the other
functions' IDs as the JSON text of an array) and `moved` are empty where the row has no
such key. The function IDs contain commas and quotes, so they are quoted with the quotes
doubled. Line ranges: `grow` 1-5, `old` 1-3, `helper` 1-3 (base), 3-5 and 7-9 (head), `fresh`
1-4, `settle` 1-3 (head); the end column is 1, the column of the closing brace.
`grow` of `edit.c` has the base columns (range 1,1-4,1) without `moved`.
`compare-moved/` gives the `moved` columns: `grow` of `changed.c` has `base_entity_id` at
line 1 (range 1,1-4,1) and `entity_id` at line 2 (range 2,1-6,1).
