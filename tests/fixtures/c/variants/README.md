# PP_VARIANT_COUNT fixture (ADR-063)

Hand derivation of `tests/fixtures/c/variants/`, owned by `crates/lcm-cli/tests/pp_variant_count.rs`.
`PP_VARIANT_COUNT` of a file in a profile is the number of distinct sets of selected conditional
arms, one set per translation unit that read the file (all its readings together). A file without a
conditional group, or read by one unit, has 1.

Profile `p` compiles `a.c` with `-DMODE_A`, `b.c` with `-DMODE_A -DEXTRA` and `c.c` with no flag.
Profile `q` compiles `a.c` with `-DMODE_A` and `broken.c`, which includes `shape.h` and then a header
that does not exist (the unit fails).

Arms of a header are numbered by the order of their starting directives (`#ifndef`/`#ifdef`/`#else`);
`g` is the include guard's `#ifndef`.

| file | p | q | derivation |
|---|---|---|---|
| `shape.h` | 2 | missing_header | arms: `g`, `#ifdef MODE_A` (A), `#else` (E). p: a {g,A}, b {g,A}, c {g,E}: three units, two sets. q: `broken.c` read it and then failed: the first failure of the profile. |
| `pair.h` | 2 | 1 | same arms; read by `a.c` {g,A} and `c.c` {g,E}: two sets. q: only `a.c` reads it: 1. |
| `same.h` | 1 | 1 | `g`, `#ifdef NEVER_DEFINED`: every unit selects {g}. |
| `hidden.h` | 1 | 1 | `#ifdef NEVER_DEFINED` contains `#ifdef EXTRA`. The inner group is in an arm no unit selects, so it is never evaluated: `b.c` defines `EXTRA` and still selects {} like the others. |
| `guard.h` | 1 | 1 | an include guard only: {g} in every unit (`a.c` reads it twice). |
| `twice.h` | 1 | 1 | `#ifdef FIRST` (F), `#else` (E), no guard. Every unit reads it twice, the first time with `FIRST` defined: the unit's set is the union {F,E}. (Distinguishing the readings would give two sets.) |
| `nested.h` | 3 | 1 | arms: `#ifdef MODE_A` (1), inner `#ifdef EXTRA` (2), inner `#else` (3), outer `#else` (4), inner `#ifdef EXTRA` (5), inner `#else` (6). a {1,3}, b {1,2}, c {4,6}: three sets. q: only `a.c`: 1. |
| `only_b.h` | 1 | missing_build_profile | read only by `b.c`: one unit. q has no unit that reads it. |
| `a.c` | 1 | 1 | a unit's own file: 1 (no conditional group). |
| `b.c` | 1 | missing_build_profile | |
| `c.c` | 1 | missing_build_profile | |
| `broken.c` | missing_build_profile | missing_header | not in p's database; in q the unit failed. |
