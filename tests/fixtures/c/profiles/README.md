# Build-profile E fixtures (ADR-002, ADR-016)

Each request analyses one file with the compile directory set to this
directory. Expected values are derived by hand from ADR-002 (origin, activation,
the base point's origin taken from the body's `{`,
`E_TOTAL = E_SOURCE + E_MACRO_BODY + E_BUILTIN_OR_GENERATED + E_UNRESOLVED`)
and ADR-004 (one base point per function, one point per `if`/`for`).

- `update.c` is the ADR-002 verification example. `-DTARGET_A=1` selects
  `if (a)`; without it `for` is selected. Either way E = base + `if (common())`
  + the selected arm's point = 3, all `source`, and the selected point is the
  one `selected_conditional_arm` point (`conditional_active` = 1). S = 4.
- `check.c` is the ADR-002 macro example. With `-DENABLE_EXTRA=1`: base and
  `if (x > 5)` are `source` (2), the `if` in `CHECK`'s replacement is
  `macro_body` (1), total 3, and `if (x > 5)` is the one conditional point.
  Without it: total 2 (source 1, macro_body 1), no conditional point. S = 2.
- `arms.c` defines `pick` in both arms of `#if TARGET_A`. The definition in
  the skipped arm is `not_applicable`. The selected one has E, and all of its
  points lie in the selected arm: the first is base + `if` = 2 with
  `conditional_active` = 2; the second is base = 1 with `conditional_active` = 1.
- `missing.c` includes a header that exists nowhere: the profile is partial
  with `missing_header`, and `after` has no E (`missing_header`).
- `host.c` includes `<stdio.h>`. Without a sysroot or `--system-include` no
  host system directory is searched, so it is `missing_header` on every host.
  With `system/` as a system include directory the stub `system/stdio.h` is
  read (it is a dependency) and `print` has E = 1 (base only).
- `target.c` selects its arm from the target's predefined `__arm__`
  (Issue #54). `arm-none-eabi-gcc` names a target Clang knows, so the driver
  uses it as the target: E = base + the two `if`s of the `__arm__` arm = 3,
  all `source`, and the two `if`s are `selected_conditional_arm` (the
  definition itself is not in an arm, so its base point is unconditional):
  `conditional_active` = 2. `gcc` has no target prefix, and an explicit
  `--target=x86_64-linux-gnu` overrides the name's prefix; both select the
  other arm: E = base + one `if` = 2, `conditional_active` = 1. S = 4.
- `badheader.c` includes `bad.h`, which is `#error x`: the profile is partial
  with a `frontend_error` located at line 1 of `bad.h` (the diagnostic
  `location`), while the translation unit's own `#include` line is not where
  Clang reported it.
- `nested.c` nests `IS_POS` inside `CHECK`. In `nested`, `CHECK(v)` gives
  the `if` and the `&&` of `CHECK`'s replacement: both `macro_body` (the
  `IS_POS` expansion adds no point), so E = base + 2 = 3 (source 1,
  macro_body 2). In `argument`, `CHECK(a && b)` puts the argument's `&&` into
  the expansion twice (inside `IS_POS(x)` and in `(x) < 10`). Tokens written in
  a macro argument are `source_file` (ADR-002), so each is one `source` point:
  E = base + `if` + `CHECK`'s `&&` + 2 = 5 (source 3, macro_body 2).
- `generated.c` defines `get_a` and `get_b` only through `GETTER`: there is no
  source function, so both are `effective_only`, each ranging over its
  `GETTER(...)` invocation. The base point's origin is the body's `{`
  (ADR-002), spelled in `GETTER`'s replacement, so it is `macro_body` (the
  name pasted by `##` does not decide it). The `?:` is `macro_body` too.
  E = 2 (macro_body 2).

`macro_trace_coverage` (ADR-002 追跡率) is `macro_body` over `macro_body` plus
the unresolved points located in a macro expansion, and null when that
denominator is 0. No point in these fixtures is unresolved, so it is 1/1 for
`check.c`, 2/2 for `nested.c` and `generated.c`, and null everywhere else.
`unresolved_expansion_count` is 0 for every complete profile here (every
expansion's range lies in a file), and null when an error withheld E.

ADR-019 (real-project validation V1):

- `builtins.c` uses `va_start`/`va_end` as Clang's `<stdarg.h>` defines them
  (`__builtin_va_start`/`__builtin_va_end`) and `__builtin_constant_p`. With
  the builtins registered there is no frontend error. `sum` is base + `for` =
  2. `folded` is base + `if` + `&&` = 3; the `?:` inside
  `__builtin_constant_p(...)` is not evaluated (Clang marks its arguments
  unevaluated), so it is not counted. All `source`.
- `context.c`: inline `asm`, `offsetof` and a block-scope `struct` have no
  point of their own and do not make E unresolved. `barrier` is base + `if` =
  2 (the `asm` comes from `BARRIER()`). `operand` is base + the `?:` in the
  `asm` input operand = 2. `offset` is base + the `?:` in the `offsetof`
  array index = 2 (written in the macro argument, so `source`). `local` is
  base + `?:` = 2. All `source`.
- `header_macros.c` includes `local_bool.h` (`#define bool _Bool` as
  `<stdbool.h>` does) and passes a parameter through `ADDRTYPE_ARG(...)`.
  The name tokens and braces are written in the file, so both functions
  correspond to their source functions. `positive` is base + `?:` = 2;
  `lookup` is base + `if` + `&&` = 3. All `source`. A name produced by a
  macro still does not correspond (`generated.c`).
- `extensions.c` (ADR-019 supplement): `va_arg`, the GNU label address
  `&&label` and `asm goto` labels have no point of their own and do not make
  E unresolved. `pick` is base + the `?:` in the `va_arg` list operand = 2
  (written in the macro argument, so `source`). `resume` is base + `?:` = 2;
  `&&again` is a label address, not a logical `&&`. `jump` is base = 1. All
  `source`.
- `computed_goto.c` (ADR-019 supplement): `goto *expr` is a `goto` with no
  point of its own (ADR-004); its target expression is evaluated. `dispatch`
  is base + the `?:` in the target = 2; the label addresses add nothing.
  `source`.
- `attributes.c` (ADR-020): attributes are properties of a declaration with
  no point of their own, wherever they are written, and their arguments are
  not counted. Compiled for `x86_64-unknown-linux-gnu`, because
  `section("x")` is not a Mach-O section name. `handler` (`naked`, inherited
  from the prototype; the `asm` adds nothing) is base = 1. `hook` (`weak`) is
  base + `?:` = 2. `kept` (`used`) is base + `if` = 2. `placed`
  (`section("x")`) is base = 1. `buffered` is base = 1; the `?:` in the
  `aligned(...)` argument is not counted. `release` is base = 1. `scoped` is
  base + `?:` = 2; `cleanup(release)` adds nothing. `pass` has a parameter
  type with an attribute written through a macro (`ADDRESS_SPACE`) and a
  `__attribute__((fallthrough))` statement; it is base + `case` + `default`
  = 3. All `source`.
- `effective_only.c` (ADR-020, ADR-022): S does not take a parenthesized
  declarator name, so no definition here has a source function. `both` and
  `wide` have their body braces written in the file (`both`: `{` 7:19, `}`
  13:1; `wide`: 16:19, 18:1), so each is one record across profiles; `generated` comes from `DEFINE(...)` and stays a record per
  profile. With `-DWIDE=1`: `both` is base + `if` + `?:` = 3, the `if` in the
  selected `#if WIDE` arm (conditional active 1); `wide` is base = 1, its `{`
  in that arm (conditional active 1). Without `WIDE`: `both` is base + `?:` =
  2; `wide` is not compiled (`not_applicable`). `generated` is the base point
  (`{` in the replacement) + the `?:` in the replacement = 2, both
  `macro_body`, in every profile. With `--profile-stats`, `both` has E_MAX 3,
  E_MIN 2, E_AVERAGE 2.5, E_RANGE 1, E_CONFIG_COUNT 2; `wide` has 1, 1, 1, 0,
  1 (the profile without it is left out); no D statistics (no D).
- `brace_identity.c` (ADR-022): every definition's body braces are written in
  the file; names come from macros. Profiles: `a` (`-DSUFFIX=a`), `b`
  (`-DSUFFIX=b`).
  - `static TASK_FUNCTION(idle, arg) {` (11:1-15:1, the `portTASK_FUNCTION`
    form): S takes it as the source function `TASK_FUNCTION`; Clang names it
    `idle` in both profiles, so `effective_name` is `idle`. S is base + `while`
    = 2 (`CHECK(arg)` is a call to S). E is base + the `if` in CHECK's
    replacement + `while` = 3 (source 2, macro_body 1, MACRO_TRACE_COVERAGE
    1/1); D = 3 - 2 = +1 in both profiles.
  - `DECLARE(stop) {` (17:1-19:1): the name is pasted (`name##_impl`);
    source function `DECLARE`, `effective_name` `stop_impl`. S and E are base
    + `?:` = 2 (all source), D 0.
  - `VARIANT(run) {` (21:1-23:1): source function `VARIANT`; Clang names it
    `run_a` in `a` and `run_b` in `b`, so `effective_name` is null with an
    `inconsistent_effective_name` warning. S and E are base = 1, D 0.
  - `int NAME(f)(void) {` (25:1-27:1, `{` 25:19, `}` 27:1): S does not take
    the parenthesized declarator, so it is one `effective_only` record by its
    braces, named `f_a` (the first profile's name) with the same warning (`a:
    f_a`, `b: f_b`). E is base = 1 in both; with `--profile-stats` 1, 1, 1, 0,
    1, no D statistics.

## `lcm report --format csv --worst-profile` (ADR-038)

`csv_worst_profile_has_four_columns_per_requested_statistic` reads the repository group
of `S_COMPLEXITY` and `E_COMPLEXITY` with `--stats sum,max`: the `S` row (6; the profile
column and the worst-profile fields empty) and the two `E` rows (profile `a`: sum 6,
max 3; profile `b`: sum 5, max 3). Both `E` rows carry the same worst profiles: `a` for
`sum` (6) and, the maximum 3 being a tie, `a` for `max` (the profile given first).
