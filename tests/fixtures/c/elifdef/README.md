# ADR-034: `#elifdef` and `#elifndef` as `#elif` arms

The directory is the `--root`. The values below are derived by hand from
ADR-034 (with ADR-004, ADR-024 and ADR-027), not taken from a run.

## Build profiles

| Profile | Entries |
|---|---|
| `p` | `a.c` (`clang -Iinclude -c FILE`) |
| `q` | `b.c`, `c.c` |

Every unit includes `include/mode.h`, one group with four arms:

| Arm | Directive | Line |
|---|---|---|
| 0 | `#ifdef FAST` | 1 |
| 1 | `#elifdef SMALL` | 3 |
| 2 | `#elifndef PLAIN` | 5 |
| 3 | `#else` | 7 |

Each arm defines `mode`. `a.c` defines `SMALL`, `b.c` defines nothing and
`c.c` defines `PLAIN` before the include; no unit defines `FAST`.

## Rules used

- `#elifdef X` is `#elif defined(X)` and `#elifndef X` is
  `#elif !defined(X)`. Each is one `PP_ELIF_COUNT`, one `P_COMPLEXITY` point
  with no `&&`/`||`, no `PP_BRANCH_COUNT`. `X` is one `PP_DEPENDENCY_COUNT`
  name, as for `#ifdef`/`#ifndef`. Depth, arms and `PP_ACTIVE_BRANCH_COUNT`
  treat them as `#elif`. They are not `unsupported_pp_conditional`.
- S/P values have no profile. A header's S/P values are the same in every
  unit that reads it (ADR-024); a disagreement would be an analysis error.

## `include/mode.h`

S/P: `PP_BRANCH_COUNT` 1 (`#ifdef`), `PP_ELIF_COUNT` 2, `PP_DEPTH` 1,
`P_COMPLEXITY` = 1 + 1 + 2 + 0 = 4, `PP_DEPENDENCY_COUNT` 3 (`FAST`,
`SMALL`, `PLAIN`). The file is `complete` with no diagnostic.

`PP_ACTIVE_BRANCH_COUNT` (arms some unit of the profile selected):

| Unit | `FAST` | `SMALL` | `PLAIN` | Selected arm |
|---|---|---|---|---|
| `a.c` | no | yes | no | 1 (`#elifdef SMALL`) |
| `b.c` | no | no | no | 2 (`#elifndef PLAIN`) |
| `c.c` | no | no | yes | 3 (`#else`) |

So `p` 1 and `q` 2 (arms 2 and 3).

The four `mode` functions (by their line): `E_COMPLEXITY` is 1 where a unit
of the profile compiles the arm, `not_applicable` where no unit does.

| `mode` at line | `p` | `q` |
|---|---|---|
| 2 | `not_applicable` | `not_applicable` |
| 4 | 1 | `not_applicable` |
| 6 | `not_applicable` | 1 |
| 8 | `not_applicable` | 1 |

## `a.c`, `b.c`, `c.c`

No conditional: `PP_BRANCH_COUNT`, `PP_ELIF_COUNT`, `PP_DEPTH` and
`PP_DEPENDENCY_COUNT` 0, `P_COMPLEXITY` 1. `PP_ACTIVE_BRANCH_COUNT` 0 in the
profile that has the file as a unit and `not_available/missing_build_profile`
in the other.
