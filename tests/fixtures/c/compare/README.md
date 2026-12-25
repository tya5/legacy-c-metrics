# ADR-033: `lcm compare`

Two roots, `base/` and `head/`, analyzed one after the other into one database
(snapshot 1 is `base`, snapshot 2 is `head`), source only. `profile/` is one
file analyzed with build profiles. The values are derived by hand from ADR-004
(`S_COMPLEXITY` is 1 plus one for each branch or loop) and ADR-033, not taken
from a run. A function ID is `["PATH",[line,column],"declaration",[]]` of the
function's start.

## Source only, `--metric S_COMPLEXITY`

| File | base | head | Rows |
|---|---|---|---|
| `keep.c` | `steady`: 1 `if` → 2 | same bytes | none (unchanged) |
| `edit.c` | `grow`: one `if` → 2 | a second `if` → 3 | `modified`, delta +1 |
| `gone.c` | `old`: 1 | no such file | `removed` |
| `new.c` | no such file | `fresh`: one `if` → 2 | `added` |
| `move.c` | `helper(int x)` at line 1: 1 | a comment line above, and the signature is `helper(int x, int y)` (value 1 still) | `removed` (line 1 ID) and `added` (line 2 ID), both `ambiguous` and each other's candidate: the signature differs, so the function is not matched as one that only moved (ADR-033 supplement, `compare-moved/`); the name is the same |
| `status.c` | `settle` is `do ++x;` without its `while`: `unknown/unproven_source_structure` | `do ++x; while (x);` → 2 (one loop) | `availability_changed`, delta null |

The rows come in the order of the paths (`edit.c`, `gone.c`, `move.c`, `new.c`,
`status.c`); in `move.c` the line 1 ID is before the line 2 ID.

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
schema version 10 (head 11). Without `--allow-incompatible` that is exit 32; a
metric whose version is the same on both sides (`FUNCTION_LOC`) is compared.
