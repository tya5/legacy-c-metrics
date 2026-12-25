# ADR-026: macro definitions

`project/` is the `--root`. `outside/` lies outside it and is reached by
`-I../outside`. The values below are derived by hand from ADR-026 (definitions,
references, availability), ADR-002 (E points and their spelling) and ADR-024
(the units that read a header decide its functions together), not taken from a
run.

## Build profiles

| Profile | Entries (compiled in `project/`) |
|---|---|
| `wide` | `main.c` (`-DWIDE -DCMD=1 -Iinclude -I../outside`), `one.c`, `two.c` |
| `narrow` | `main.c` (`-DCMD=1 -Iinclude -I../outside`) |
| `broken` | `main.c` (`-DBROKEN -DCMD=1 -Iinclude -I../outside`): its `#error` stops the unit (`frontend_error`) |

Files of the snapshot: `main.c`, `one.c`, `two.c`, then the headers the units
read under the root by path: `include/limits.h`, `shared.h`. `outside/outside.h`
is read but outside the root.

## Definitions

Every `#define` of a file is one definition (both `WIDTH` arms included), so
each file's `macros` has `M_DEFINITION_COUNT` entries. The ID is (path, the name
token's [line, col]); every name here is at column 9. `-DWIDE`, `-DCMD=1`,
`-DBROKEN` and `outside.h`'s `OUTSIDE_FLAG` are no definitions, and their
references are counted nowhere.

`M_PARAMETER_COUNT`: `INNER`, `OUTER`, `LOCAL`, `D` have 1; `LOG(fmt, ...)` has 2
(`...` is one); `NAMED(args...)` has 1 (`args...` is one); object-like ones are
`not_applicable`.

## References per profile

A reference is a written call position; `defined(...)`, `#ifdef`, `#ifndef` and
`#undef` are not expansions.

- `LEVEL` (main.c 1): `#if LEVEL > 1` in `include/limits.h` 15 → 1 in `wide`
  and `narrow`.
- `LOCAL` (main.c 16): `LOCAL(a)` in main.c 19 → 1.
- `WIDTH` (limits.h 5, `#if defined(WIDE)` arm): in `wide` `#if ... WIDTH > 16`
  (main.c 9) and the `LOG` argument (main.c 19) → 2. `outside.h`'s
  `#if WIDTH > 0` is written outside the root, so not counted. In `narrow` the
  arm is skipped → `not_applicable`.
- `WIDTH` (limits.h 7, `#else` arm): the same two positions in `narrow` → 2;
  `not_applicable` in `wide`.
- `INNER` (limits.h 10): only written in `OUTER`'s replacement (limits.h 11).
  `OUTER` expands twice, but the written position is one → 1. `#ifdef INNER`
  is not counted.
- `OUTER` (limits.h 11): two positions in main.c 19 → 2. `#ifndef OUTER` is
  not counted.
- `LOG`, `NAMED`: one position each in main.c 19 → 1. `defined(LOG)` is not
  counted.
- `LIMITS_H` (only `#ifndef`), `UNUSED_MACRO` (only `#undef`) → 0.
- `TWO` (two.c 1): only `#ifdef TWO` in shared.h → 0 in `wide`. No unit of
  `narrow` or `broken` reads two.c → `not_available/missing_build_profile`.
- `D` (shared.h 1): `one.c` expands shared.h 4 and 8; `two.c` expands 4 and
  the two on line 6. The union of positions is 4 (line 4 counted once). Not
  read in `narrow` or `broken` → `missing_build_profile`.

In `broken` the one unit that reads main.c and `include/limits.h` fails, so all
their definitions are `not_available/frontend_error`.

Every expansion range here lies in one file: `M_UNRESOLVED_EXPANSION_COUNT` is 0
wherever references are counted (same availability otherwise).

## `MACRO_TRACE_COVERAGE` per profile

E points spelled in a replacement list belong to that definition:

- `f` (main.c 18): the `?` of `INNER`'s replacement twice (through the two
  `OUTER` calls) and the two `&&` of `LOCAL`'s replacement. `INNER` 2/2,
  `LOCAL` 2/2 in `wide` and `narrow`. `OUTER`, `LOG`, `NAMED` and the object-like
  macros spell no point: denominator 0 → null (`not_applicable`).
- `pick` (shared.h 3) is compiled by `one.c` (the `?` of `D` twice) and by
  `two.c` (three times): the units attribute different points to `D`, so `D`'s
  coverage in `wide` is `unknown/translation_unit_dependent` (ADR-026
  supplement).

## Exclusion

With `exclude = ["include/**"]` and profile `wide`, `include/limits.h` is not
analyzed: the reference to `LEVEL` written there is not counted (`LEVEL` 0),
and `excluded_file_count` is 1. `LOCAL` keeps 1 and 2/2.
