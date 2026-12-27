# ADR-051: `PUBLIC_API_COUNT` and `STATIC_FUNCTION_RATIO`

Analyzed by `crates/lcm-cli/tests/linkage.rs` with `--root` this directory and two build
profiles: `p` (the units `main.c`, `other.c`, `data.c`, `broken.c`) and `q` (`main.c` with
`-DWITH_EXTRA`, and `other.c`). Every value below is derived by hand from the ADR and from C's
linkage rules (C17 6.2.2; a tentative definition is 6.9.2), not from the tool.

A function definition counts in `STATIC_FUNCTION_RATIO`'s denominator when `FUNCTION_COUNT`
in E counts it (ADR-041): defined in the profile, in an arm the profile compiles. Its
numerator is the ones with internal linkage (`static`, `static inline`, a `static` hidden
by a macro). `PUBLIC_API_COUNT` is the function definitions with external linkage plus the
file-scope variable definitions with external linkage.

## `main.c`

| Definition | Linkage | Why |
|---|---|---|
| `plain` | external | no storage class |
| `hidden` | internal | `static` |
| `sinline` | internal | `static inline` |
| `c99inline` | external | `inline` without `static` has external linkage (it provides no external definition, but Clang's linkage is what the ADR counts) |
| `extinline` | external | `extern inline` |
| `macro_static` | internal | `PRIVATE` is `#define PRIVATE static`: seen after expansion |
| `extra` | external | only in the arm of `#ifdef WITH_EXTRA`: a definition of profile `q` only, so not counted in `p` |

Variables (external linkage definitions): `tentative` (written twice, one tentative
definition of one variable: 1), `defined` (1), `later` (a tentative definition followed by a
full one: 1), `ext_init` (`extern` with an initializer is a definition: 1), `table` (a `const`
object has external linkage in C: 1) = 5. Not counted: `declared` (only `extern`),
`internal_var` (`static`), `macro_var` (`PRIVATE int`, internal).

| Profile | Functions | Internal | External | `PUBLIC_API_COUNT` | `STATIC_FUNCTION_RATIO` |
|---|---|---|---|---|---|
| `p` | 6 | 3 | 3 | 3 + 5 = 8 | 3 / 6 = 0.5 |
| `q` | 7 | 3 | 4 | 4 + 5 = 9 | 3 / 7 |

## `other.c`

`other_fn` (external) only; the headers' definitions belong to the headers.
`PUBLIC_API_COUNT` 1, `STATIC_FUNCTION_RATIO` 0 / 1 = 0 in both profiles.

## `data.c` (profile `p` only)

No function. `only_data` and `only_tentative` are external, `hidden_data` is `static`:
`PUBLIC_API_COUNT` 2, and `STATIC_FUNCTION_RATIO` 0 / 0, `not_applicable` (the counts are
kept). Profile `q` has no unit that is or reads `data.c`: both are `not_available` with
`missing_build_profile`, as `FUNCTION_COUNT` in E is (ADR-024).

## `broken.c` (profile `p` only)

It includes a header that does not exist: an error withholds E, so both are `not_available`
with `missing_header`, as `FUNCTION_COUNT` in E is; none in `q`.

## Headers read by both units (ADR-024)

A header's definitions are counted once per profile, not once per unit that reads it.

- `shared.h`: `shared_inline` (`static inline`, internal), `shared_fn` (external) and the
  tentative definition `shared_var` (external). Both units give the same linkages and the
  same variable: `PUBLIC_API_COUNT` 1 + 1 = 2, `STATIC_FUNCTION_RATIO` 1 / 2.
- `varying.h`: `V int varied(void)` where `V` is `static` when `HIDE` is defined. `main.c`
  defines `HIDE` and `other.c` does not, so the units give `varied` internal and external
  linkage: the profile's values are `unknown` with `translation_unit_dependent` (no
  representative is chosen) and a warning names both units. Its E is the same in both
  units, so `FUNCTION_COUNT` in E is 1.
- `vars.h`: `only_here` is defined unless `HIDE`. `main.c` finds none and `other.c` finds
  one: `PUBLIC_API_COUNT` is `unknown` with `translation_unit_dependent` and a warning names
  the units. The header has no function, so `STATIC_FUNCTION_RATIO` is 0 / 0,
  `not_applicable`.
