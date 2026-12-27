# ADR-055: file symbol dependencies

The directory is the `--root`. Two profiles: `p` is `clang -c` of `main.c`, `data.c`,
`ops.c` and `alt.c`; `q` leaves out `alt.c`. Every value below is derived by hand from
ADR-055 and its supplement, not taken from a run.

## References (name, use, where its definition is)

A reference is a file-scope function or variable named by code written in the file: its
functions' bodies (the evaluated tree, plus the initializers of local `static` variables)
and its file-scope initializers. A definition in the referencing unit binds there;
otherwise the profile's external-linkage definitions of the same kind decide by name (one:
that file, two or more: `ambiguous`, none: `external`).

| File | References | Why |
|---|---|---|
| `data.c` | `counter` data → `data.c`, `hidden` data → `data.c` | `cursor = &counter` (initializer) and `++counter`; `int counter;` is a tentative definition, so the unit's own; `calls` is a local `static`, no reference |
| `ops.c` | `counter` data → `data.c` | only declared in `ops.c`; the one definition is `data.c`'s tentative one |
| `alt.c` (`p` only) | `limit` data → `data.c` | in the initializer of the local `static` `base` (supplement 1 A) |
| `main.c` | `twice` address → `ops.c`; `square` address → `main.c`; `helper` address → `ambiguous` in `p`, `ops.c` in `q`; `counter`, `limit` data → `data.c`; `ext_flag` data → `external`; `apply` call → `main.c`; `clamp` call → `util.h` | `table`'s initializer holds `twice` and `square`; `apply(helper, …)` and `apply(twice, …)` pass functions; `helper` is defined in `ops.c` and `alt.c` (`p`), in `ops.c` only (`q`); `ext_flag` has no definition; `sizeof(spare)` is not evaluated, so `spare` is no reference; `f(x)` goes through a pointer |
| `util.h` | `local_max` call → `main.c` in the unit of `main.c`, → `ops.c` in the unit of `ops.c` | each unit defines `local_max` itself, so the reference binds to a different file per unit |

## Values

`EXTERNAL_SYMBOL_COUNT`: distinct names with external linkage whose definition is not in
the file. `DATA_COUPLING` / `CONTROL_COUPLING`: distinct other analyzed files holding the
definition of a `data` / `address` reference (`ambiguous` and `external` count in neither).

| File | `p` | `q` | Why |
|---|---|---|---|
| `data.c` | 0, 0, 0 | 0, 0, 0 | every reference is to its own definitions |
| `ops.c` | 1, 1, 0 | 1, 1, 0 | `counter` |
| `alt.c` | 1, 1, 0 | `missing_build_profile` ×3 | `limit`; not built in `q` (`FUNCTION_COUNT` E's availability) |
| `main.c` | 5, 1, 1 | 5, 1, 1 | external names `counter`, `ext_flag`, `helper`, `limit`, `twice` (`apply` is its own, `square`/`clamp` are `static`); data → `data.c`; address → `ops.c` (`helper` is `ambiguous` in `p`; `ops.c` in `q`, already counted) |
| `util.h` | `translation_unit_dependent` ×3 | same | the two units bind `local_max` to different files |

## Stored references (`address` and `data`; `call` is in ADR-046's edges)

- `alt.c` `p`: `limit` data → `data.c`.
- `data.c` both: `counter` data → `data.c`; `hidden` data → `data.c`.
- `main.c` both: `counter` data → `data.c`; `ext_flag` data external; `helper` address
  ambiguous (`p`) / → `ops.c` (`q`); `limit` data → `data.c`; `square` address → `main.c`;
  `twice` address → `ops.c`.
- `ops.c` both: `counter` data → `data.c`.
- `util.h`: none (its values are unknown).

## `lcm report`

`--group-by file` gives each file's value as its `sum`; `--group-by directory` is
`unsupported_aggregation` (no group graph yet).
