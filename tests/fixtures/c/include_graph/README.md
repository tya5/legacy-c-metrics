# ADR-035: the include graph and the include metrics

The directory is the `--root`. The values below are derived by hand from
ADR-035 (with ADR-024 for the analyzed files), not taken from a run.

## Files

| File | Include directives (line) |
|---|---|
| `main.c` | `"a.h"` (1), `"self.h"` (2), `"extra.h"` (4, inside `#ifdef EXTRA`) |
| `other.c` | `"a.h"` (1) |
| `broken.c` | `"a.h"` (1), `"missing.h"` (2, no such file) |
| `include/a.h` | guard `A_H`; `"b.h"` (3), `<stdint.h>` (4), `<port.h>` (5) |
| `include/b.h` | guard `B_H`; `"a.h"` (3) |
| `include/self.h` | guard `SELF_H`; `"self.h"` (3) |
| `include/extra.h` | none |
| `port/one/port.h`, `port/two/port.h` | none |

Every directive is in column 1.

## Build profiles

Every entry is `clang -Iinclude -IPORT [FLAGS] -c FILE`.

| Profile | Entries (PORT, FLAGS) |
|---|---|
| `p` | `main.c` (`port/one`), `other.c` (`port/two`) |
| `q` | `main.c` (`port/one`, `-DEXTRA`) |
| `r` | `main.c` (`port/one`), `broken.c` (`port/one`) |

## Rules used

- An edge is (file the directive is written in, position of its `#`, file
  Clang resolved). Only processed directives count: `main.c`'s line 4 only
  where `EXTRA` is defined (`q`). A directive whose file an include guard
  skips is still processed: `b.h`'s `"a.h"` while `a.h` is open (the guarded
  cycle `a.h` <-> `b.h`), and `self.h`'s `"self.h"` (a self include).
- `<stdint.h>` resolves outside the root: the external node `<stdint.h>`, a
  leaf.
- `a.h` line 5 resolves to `port/one/port.h` in `main.c`'s unit and to
  `port/two/port.h` in `other.c`'s: in `p` both edges, one position.
- Values are per profile, on the union of its units' edges:
  - `INCLUDE_COUNT`: distinct positions.
  - `INCLUDE_FAN_OUT`: distinct direct targets.
  - `RECURSIVE_INCLUDE_COUNT`: distinct nodes reachable, without the file
    itself.
  - `INCLUDE_FAN_IN`: distinct files with an edge to the file. A self edge
    counts the file itself.
  - `CIRCULAR_INCLUDE_COUNT`: 1 in a strongly connected component of two or
    more files, or with a self edge.
- A file no unit of the profile read: `missing_build_profile` for all five.
  A file a failed unit read: that unit's reason for all five. Any failed unit
  in the profile: its reason for the three graph values. A failed unit
  records no edge.

## Profile `p`

Edges: `main.c` -> `a.h`, `self.h`; `other.c` -> `a.h`;
`a.h` -> `b.h`, `<stdint.h>`, `port/one/port.h`, `port/two/port.h`;
`b.h` -> `a.h`; `self.h` -> `self.h`.

| File | Count | Fan-out | Recursive | Fan-in | Circular |
|---|---|---|---|---|---|
| `main.c` | 2 | 2 | 6 (`a.h`, `self.h`, `b.h`, `<stdint.h>`, both `port.h`) | 0 | 0 |
| `other.c` | 1 | 1 | 5 (`a.h`, `b.h`, `<stdint.h>`, both `port.h`) | 0 | 0 |
| `include/a.h` | 3 | 4 | 4 (`b.h`, `<stdint.h>`, both `port.h`) | 3 (`main.c`, `other.c`, `b.h`) | 1 |
| `include/b.h` | 1 | 1 | 4 (`a.h`, `<stdint.h>`, both `port.h`) | 1 (`a.h`) | 1 |
| `include/self.h` | 1 | 1 | 0 | 2 (`main.c`, `self.h`) | 1 |
| `include/extra.h` | not read: `missing_build_profile` | | | | |
| `port/one/port.h` | 0 | 0 | 0 | 1 (`a.h`) | 0 |
| `port/two/port.h` | 0 | 0 | 0 | 1 (`a.h`) | 0 |

## Profile `q`

Edges: `main.c` -> `a.h`, `self.h`, `extra.h`;
`a.h` -> `b.h`, `<stdint.h>`, `port/one/port.h`; `b.h` -> `a.h`;
`self.h` -> `self.h`.

| File | Count | Fan-out | Recursive | Fan-in | Circular |
|---|---|---|---|---|---|
| `main.c` | 3 | 3 | 6 (`a.h`, `self.h`, `extra.h`, `b.h`, `<stdint.h>`, `port/one/port.h`) | 0 | 0 |
| `other.c` | not a unit of `q`: `missing_build_profile` | | | | |
| `include/a.h` | 3 | 3 | 3 | 2 (`main.c`, `b.h`) | 1 |
| `include/b.h` | 1 | 1 | 3 (`a.h`, `<stdint.h>`, `port/one/port.h`) | 1 | 1 |
| `include/self.h` | 1 | 1 | 0 | 2 | 1 |
| `include/extra.h` | 0 | 0 | 0 | 1 (`main.c`) | 0 |
| `port/one/port.h` | 0 | 0 | 0 | 1 | 0 |
| `port/two/port.h` | not read: `missing_build_profile` | | | | |

## Profile `r`

`broken.c` fails with `missing_header` (the second unit). `main.c` records
the same edges as in `p` without `port/two/port.h`; `broken.c` records none.

| File | Count | Fan-out | Recursive, fan-in, circular |
|---|---|---|---|
| `main.c` | 2 | 2 | `missing_header` (a unit of `r` failed) |
| `include/self.h` | 1 | 1 | `missing_header` |
| `broken.c`, `include/a.h`, `include/b.h`, `port/one/port.h` | read by `broken.c`: `missing_header` for all five | | |

## Report

The five metrics are graph-derived (ADR-021): `lcm report` gives
`unsupported_aggregation` for each.
