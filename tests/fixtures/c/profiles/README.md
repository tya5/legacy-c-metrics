# Build-profile E fixtures (ADR-002, ADR-016)

Each request analyses one file with the compile directory set to this
directory. Expected values are derived by hand from ADR-002 (origin, activation,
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
