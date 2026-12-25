# ADR-027: undefined names and the command's warning options

The directory is the `--root`; `u.c` is the only file. The values are derived
by hand from ADR-027 and its supplement (2026-12-26): a name counts when Clang
evaluated it as 0 in an `#if`/`#elif` (the `-Wundef` set), and the analysis
keeps the command's handling of diagnostics (ADR-016: the invocation drops the
command's warning options and ignores warnings, so no warning becomes an error
and none is reported).

## Build profiles

Every profile compiles `u.c` alone; only the warning options differ.

| Profile | Command |
|---|---|
| `plain` | `clang -c u.c` |
| `werror` | `clang -Werror -c u.c` |
| `wundef` | `clang -Wundef -c u.c` |
| `wundef_error` | `clang -Werror=undef -c u.c` |
| `prefix` | `clang -Wundef-prefix=ALO -Werror -c u.c` |

## Conditions

`ON` is 1, `ID(x)` is `(x)`, `INDIRECT` expands to `HIDDEN`.

| Line | Condition | Arm selected | Names evaluated as 0 |
|---|---|---|---|
| 5 | `defined(GUARDED) && GUARDED` | no | none: the left side is 0, `GUARDED` is skipped |
| 8 | `ON \|\| SKIPPED` | yes | none: the left side is 1, `SKIPPED` is skipped |
| 11 | `ALONE` | no | `ALONE` |
| 14 | `ID(ARGUMENT)` | no | `ARGUMENT`, inside a macro invocation: not counted |
| 17 | `INDIRECT` | no | `HIDDEN`, inside an expansion: not counted |
| 21 | `AFTER_PRAGMA`, after `#pragma clang diagnostic ignored "-Wundef"` | no | `AFTER_PRAGMA` |
| 25 | `AFTER_ERROR`, after `#pragma clang diagnostic error "-Wundef"` | no | `AFTER_ERROR` |

## Expected values, every profile

- `PP_ACTIVE_BRANCH_COUNT` (scope E): 1 (line 8).
- `PP_UNDEFINED_MACRO_COUNT` (scope M): {AFTER_ERROR, AFTER_PRAGMA, ALONE} → 3.
- E stays available: neither `-Werror`, `-Werror=undef`, `-Wundef-prefix` nor
  the pragma at line 24 makes an error of an undefined name.
- The analysis reports no diagnostic.
