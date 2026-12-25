# ADR-027: preprocessor metrics per build profile

The directory is the `--root`. The values below are derived by hand from
ADR-027 (arms, union over the units, undefined names) and ADR-024 (the units of
a profile read the header together), not taken from a run.

## Build profiles

| Profile | Entries |
|---|---|
| `p` | `a.c` (`clang -Iinclude -c a.c`), `b.c` (`clang -Iinclude -c b.c`) |
| `q` | `a.c` (`clang -DTRACE -DLEVEL=3 -Iinclude -c a.c`) |

`a.c` defines `MODE 1`, `b.c` defines `MODE 2`; both include
`include/guard.h`. Files: `a.c`, `b.c`, then `include/guard.h`.

## Arms

An arm is the range an `#if`/`#ifdef`/`#ifndef`/`#elif`/`#else` starts,
numbered in source order.

`include/guard.h`: 0 `#ifndef GUARD_H` (1, the include guard), 1 `#if MODE == 1`
(4), 2 `#elif MODE == 2` (6), 3 `#else` (8), 4 `#if MODE == 1` (13, in `pick`),
5 `#else` (15, in `pick`).

`a.c`: 0 `#if defined(FEATURE) || LEVEL > 2` (5), 1 `#if INNER` (7), 2 `#else`
(9), 3 `#elif __has_include("guard.h") && HASX` (12), 4 `#else` (14), 5
`#ifdef TRACE` (19, in `f`), 6 `#if MODE > 0 || DEBUG_LEVEL || ID(ARG)` (22, in
`f`).

`b.c` has none.

## `PP_ACTIVE_BRANCH_COUNT` (scope E)

- `include/guard.h`, profile `p`: `a.c` selects 0, 1, 4; `b.c` selects 0, 2, 5.
  The union is {0, 1, 2, 4, 5} → 5. Arm 3 is selected by neither. Profile `q`
  (`a.c` only): {0, 1, 4} → 3. The guard is counted.
- `pick` (arms 4–5): `p` {4, 5} → 2; `q` {4} → 1. `other` is in arm 3, which no
  unit selects in either profile → `not_applicable`.
- `a.c`, profile `p`: arm 0 is false (`FEATURE` and `LEVEL` undefined), so the
  nested 1 and 2 are not evaluated; 3 is false (`HASX` is 0); 4 is selected; 5
  is not (`TRACE` undefined); 6 is selected. {4, 6} → 2. Profile `q`: 0 is true
  (`LEVEL` 3), 1 is false, 2 is selected, 3 and 4 are skipped after 0, 5 and 6
  are selected. {0, 2, 5, 6} → 4.
- `leveled` (in arm 0, no arm of its own): `p` skips it → `not_applicable`; `q` →
  0. `f` (arms 5–6): `p` {6} → 1; `q` {5, 6} → 2.
- `b.c` and `g`: 0 in `p`; no unit of `q` reads `b.c` →
  `not_available/missing_build_profile`.

## `PP_UNDEFINED_MACRO_COUNT` (scope M)

Names written in an evaluated `#if`/`#elif` that were no macro then; not the
operand of `defined`, not `__has_*` and its operand, not the arguments of a
macro invocation (`ARG` in `ID(ARG)`).

- `a.c`, profile `p`: arm 0 gives `LEVEL` (`FEATURE` is a `defined` operand),
  arm 3 gives `HASX`, arm 6 gives `DEBUG_LEVEL` (`MODE` and `ID` are macros);
  `#if INNER` is not evaluated, `#ifdef TRACE` is no expression. {DEBUG_LEVEL,
  HASX, LEVEL} → 3. Profile `q`: arm 0 has no undefined name (`LEVEL` is 3),
  arm 1 gives `INNER`, arm 3 is not evaluated (arm 0 was taken), arm 6 gives
  `DEBUG_LEVEL`. {DEBUG_LEVEL, INNER} → 2.
- `include/guard.h`: `MODE` is defined in every unit → 0 in `p` and `q`.
- `b.c`: 0 in `p`; `missing_build_profile` in `q`.
