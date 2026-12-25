# ADR-024: project headers

`project/` is the `--root`. `vendor/` lies outside it and is reached by
`-I../vendor` from `a.c`. The values below are derived by hand from ADR-002
(E points and origins), ADR-004 (S), ADR-016/ADR-022 (profiles, records) and
ADR-024 (translation-unit agreement), not taken from a run.

## Build profiles

| Profile | Entries (compiled in `project/`) |
|---|---|
| `p` | `a.c` (`clang -I../vendor -c a.c`), `b.c` (`clang -c b.c`) |
| `q` | `c.c` (`clang -c c.c`) |

`a.c` defines `WIDE 1` and `ONLY_A`; `b.c` defines `WIDE 0`. Both include
`include/shared.h`; only `a.c` includes `<vendor.h>`.

## Files of the snapshot

Without FILE arguments the files are the databases' files in first-seen order
(`a.c`, `b.c`, `c.c`), then the files the analyzed units read under the root,
by path: `include/shared.h`. `vendor/vendor.h` is read but outside the root, so
it is not a file of the snapshot.

`include/shared.h` in profile `p`: read by `a.c` and `b.c` (in that order),
both complete, so `analysis_status` is `complete`, the hashes are null and
`translation_units` is `["a.c", "b.c"]`. In profile `q` no unit reads it:
`not_analyzed`, nulls, and its E/D are `not_available/missing_build_profile`.

## Functions of `include/shared.h`

The whole header is inside the include guard `#ifndef SHARED_H` (lines 1–36).
Clang recognizes it as the file's controlling macro, so it is not a conditional
arm for activation (ADR-002, 2026-12-26): a point counts in
`E_CONDITIONAL_ACTIVE_COUNT` only inside another conditional group (`#if WIDE`,
`#ifdef ONLY_A`).

| Function | S | `a.c` E | `b.c` E | Profile `p` |
|---|---|---|---|---|
| `same` (6:1–10:1) | 1 + `if` = 2 | base + `if` = 2 | 2 | agreed: E 2 (source 2), conditional 0, D 0 |
| `varies` (12:1–20:1) | 1 + `if` + `if` = 3 (both arms) | `WIDE` 1: base + 2 `if` = 3 | `WIDE` 0: base + `if` = 2 | `unknown/translation_unit_dependent` for E and D, with a warning naming `a.c` and `b.c` |
| `only_a` (23:1–27:1, in `#ifdef ONLY_A`) | 2 | 2 | skipped arm | only `a.c` compiles it: E 2, conditional 2, D 0 |
| `never` (31:1–31:43, in `#ifdef NEVER`) | 1 | skipped arm | skipped arm | `not_applicable` for E and D |

All points are written in the header, so every E above is `E_SOURCE`. No
expansion while lexing the header is unresolved: `M_UNRESOLVED_EXPANSION_COUNT`
is 0 in both units, so 0 in profile `p`.

`GETTER(1);` (34:1–34:9) generates `get_1`, whose braces come from the macro
body: an `effective_only` record of profile `p` only (ADR-022), one record for
both units (ADR-024, keyed by the header, the expansion start 34:1 and the name
`get_1`). Its only point is the base point, whose origin is the `{` in the
macro body: E 1 = `E_MACRO_BODY` 1, conditional 0 (the definition is only in
the guard), `MACRO_TRACE_COVERAGE` 1/1. Both units agree.

## A header named as a FILE

`lcm analyze --compile-commands p=… include/shared.h a.c` analyzes only the unit
`a.c`; the header is the first file, read by `a.c` alone, so its profile entry
lists `["a.c"]` and `varies` is the value of `a.c`: E 3 (source 3, conditional
1: only the `if (x > 1)` inside `#if WIDE`; the base point at the definition
and `if (x)` are outside any arm but the guard), D 0 (ADR-024 supplement: a file's role is decided per profile, not by being
named).

## Exclude

With `exclude = ["include/**"]` (ADR-023), `include/shared.h` is not added
although both units read it: the files are `a.c` and `b.c`, and
`excluded_file_count` is 1 whether or not the header is also named as a FILE
(one file, counted once). The units keep their own E: `a` has no branch, E 1.

## A feature condition around a file

`feature.c` (profile `r`: `clang -DFEATURE=1 -c feature.c`) is wholly inside
`#if FEATURE`. That is not a controlling macro (`#if FEATURE`, not `#ifndef`),
so it stays a conditional arm (ADR-002): `feature` has S 1 + `if` = 2, E base +
`if` = 2 (source 2), both points in the selected arm, conditional 2, D 0. The
header it reads keeps its guard rule: `same` in profile `r` is E 2,
conditional 0.
