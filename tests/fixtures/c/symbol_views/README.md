# ADR-055: the views of one file that several units observe

The directory is the `--root`; one profile `p` of `def.c`, `s1.c`, `s2.c`, `inc.c`, `user.c`
(in this order). Values are derived by hand, not taken from a run.

- `sv.h` is read by `s1.c` and `s2.c`, which see the same references (`shared`, a `data`
  reference whose definition is in no unit's analyzed files, so the profile decides by name:
  `def.c`'s tentative definition). The two views are one view, so the header is not
  `translation_unit_dependent`: `EXTERNAL_SYMBOL_COUNT` 1 (`shared`), `DATA_COUPLING` 1
  (`def.c`), `CONTROL_COUPLING` 0.
- `inc.c` is a unit and is also read by `user.c`, which defines `FROM_USER` first, so `user.c`
  sees a different `bump` that references `counter2`. The file's own unit decides (ADR-024):
  `inc.c` references nothing, 0, 0, 0. If the read view decided, `inc.c` would reference
  `counter2` (1, 1, 0).
- `user.c` references `bump` (a `call`, external linkage, defined in `inc.c`): 1, 0, 0.
- `def.c`, `s1.c` (`get` has internal linkage) and `s2.c`: 0, 0, 0.
