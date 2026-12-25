# ADR-032: macro redefinitions, unused definitions, multiple evaluation and side effects

The directory is the `--root`. The values below are derived by hand from
ADR-032 and its supplement (2026-12-26), not taken from a run.

## Build profiles

| Profile | Entries |
|---|---|
| `p` | `a.c`, `b.c` (`clang -Iinclude -c FILE`) |
| `q` | `b.c` |

`a.c` includes `include/guard.h` twice and `include/conf.h` once. `b.c`
includes `include/guard.h`, `include/select.h` and `include/conf.h` once
each. No unit reads `a.c` in `q`, so every per-profile value of `a.c` and its
definitions is `not_available/missing_build_profile` there.

## Rules used

- **`M_MULTIPLE_EVALUATION_COUNT`** (per definition, no profile, from the
  source): the parameters of a function-like macro (`__VA_ARGS__` included)
  written at two or more positions of the replacement list, where a position
  that is an operand of `#` or `##` does not count. Object-like:
  `not_applicable`. A parameter list that is not closed:
  `unknown/unproven_source_structure`, as for `M_PARAMETER_COUNT`.
- **`M_SIDE_EFFECT_COUNT`** (per definition, per profile): the source call
  positions where an argument for a parameter that the definition Clang used
  expands twice or more (the same rule) is written with an assignment, a
  compound assignment, `++`, `--` or a call shape: an identifier token, not a
  keyword such as `sizeof`, followed by `(` (macro calls included). Once per
  position. Available like `M_EXPANSION_TOKENS` (an object-like macro has 0).
- **`M_REDEFINITION_COUNT`** (per file, per profile): the file's `#define`s
  that some unit of the profile processed while a different definition of the
  name was active and the replacement lists were not identical (Clang's
  `-Wmacro-redefined` cases). An identical redefinition and a definition after
  `#undef` are not counted. In a header, any unit of the profile counts.
- **`M_UNUSED_COUNT`** (per file, per profile): the file's definitions that
  the profile does not skip everywhere, whose `M_REFERENCE_COUNT` is 0, and
  that no `defined`, `#ifdef`, `#ifndef`, `#elifdef` or `#elifndef` found
  (Clang points the test at the definition that is active). The definitions
  of the include guard Clang recognized for the file (its controlling macro)
  count as tested; nothing is linked by name alone.

## `a.c`

| Definition | Multiple evaluation | Why |
|---|---|---|
| `SQ(x) ((x) * (x))` | 1 | `x` at two positions |
| `SHOW(x) (puts(#x), (x))` | 0 | `#x` is not a position; `x` once |
| `CAT(a, b) (a##b + a##b)` | 0 | every `a` and `b` is an operand of `##` |
| `BOTH(...) ((__VA_ARGS__) + (__VA_ARGS__))` | 1 | `__VA_ARGS__` twice |
| `MAX(a, b) ((a) > (b) ? (a) : (b))` | 2 | `a` and `b` twice each |
| `NEXT() (++counter)` | 0 | no parameter |
| `OPEN(x` (in `#if 0`) | `unknown/unproven_source_structure` | the list is not closed |
| the object-like ones | `not_applicable` | |

Side effects in `p`, from the calls in `use`:

| Call | Counted | Why |
|---|---|---|
| `SQ(i++)` | yes | `++` |
| `SQ(f())` | yes | `f` followed by `(` |
| `SQ(NEXT())` | yes | a macro call is a call shape |
| `SQ(a)` | no | |
| `SQ(sizeof(a))` | no | `sizeof` is a keyword, and `a` is followed by `)` |
| `MAX(a, i += 2)` | yes | `+=` in `b`, which `MAX` expands twice |
| `SHOW(i++)` | no | `SHOW` expands `x` once |
| `BOTH(i--, 1)` | yes | `__VA_ARGS__` expands twice |
| `CAT(1, 2)` | no | no parameter is a position |

So `M_SIDE_EFFECT_COUNT` in `p` is `SQ` 3, `MAX` 1, `BOTH` 1 and 0 for the
other definitions, except `OPEN`, which is in an arm the profile skipped
(`not_applicable`).

Redefinitions in `p` (the `a.c` unit):

| Line | Directive | Counted | Why |
|---|---|---|---|
| 32 | `#define MODE 2` | yes | `guard.h` defined `MODE` as `1` |
| 33 | `#define LIMIT 10` | no | no active definition |
| 35 | `#define LIMIT 10` | no | identical |
| 37 | `#define LIMIT 20` | yes | different |
| 40 | `#define LIMIT 30` | no | after `#undef LIMIT` |
| 43 | `#define LEVEL 1` | no | no active definition |

`M_REDEFINITION_COUNT`: `p` 2.

Unused in `p`: every function-like definition is called in `use`; `MODE` and
each `LIMIT` are referenced in the enumerator after them; `LEVEL` in `lv`;
`FEATURE` is tested by `#ifdef FEATURE`; `OTHER` by `defined(OTHER)`.
`OPEN` is skipped by the profile, so it is not counted.
`#ifndef BUFSIZE_DEFAULT` / `#define BUFSIZE_DEFAULT 64` is the default-value
pattern: the `#ifndef` runs while `BUFSIZE_DEFAULT` is undefined, so it finds
no definition, and nothing references the definition. `M_UNUSED_COUNT`:
`p` 1 (`BUFSIZE_DEFAULT`).

## `b.c`

`enum { early = MODE }` references `guard.h`'s `MODE` before `b.c` defines
`MODE` again as `1`, which is identical and not counted; `b` references
`b.c`'s `MODE`. `PICK_B` is referenced nowhere, but `select.h`'s
`#elifdef PICK_B` finds it. Both profiles: `M_REDEFINITION_COUNT` 0,
`M_UNUSED_COUNT` 0, every `M_SIDE_EFFECT_COUNT` 0.

## `include/guard.h`

Clang recognizes `GUARD_H` as the file's include guard (its `#ifndef` is the
first token and its `#endif` the last). When the guard's `#ifndef` runs,
`GUARD_H` is not defined, so the test finds no definition, and the second
inclusion in `a.c` is not entered at all; by the supplement the definition of
`GUARD_H` is tested. `MODE` is referenced by `b.c`'s `early` (in both
profiles). `SPARE` is never referenced. `M_UNUSED_COUNT`: `p` 1, `q` 1
(`SPARE`). `M_REDEFINITION_COUNT`: 0.

## `include/conf.h`

`#define LEVEL 2` is a redefinition in the `a.c` unit (`a.c` defined `LEVEL`
as `1` before including it) and not in the `b.c` unit. `M_REDEFINITION_COUNT`:
`p` 1 (one unit of `p` is enough), `q` 0. `b` references it:
`M_UNUSED_COUNT` 0 in both.

## `include/select.h`

`#ifdef PICK_A` is false, so the first `PICKED` is in a skipped arm
(`not_applicable`, not counted); `#elifdef PICK_B` is true (`b.c` defined
`PICK_B`), and the second `PICKED` is never referenced. `M_UNUSED_COUNT`: 1 in
both profiles. `M_REDEFINITION_COUNT`: 0. (The S index does not support
`#elifdef`, so the file's own analysis status is `partial`; that does not
change these values.)
