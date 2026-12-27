# ADR-060: header coupling and macro coupling

`project/` is the `--root`; `outside/` is outside it. Every unit is `clang -c -DEXTRA=1
-I../outside <file>`. Two profiles: `p` builds `a.c`, `b.c`, `c.c`; `q` builds `a.c`, `b.c`
and `bad.c`, whose `#error` is a `frontend_error`. Every value below is derived by hand
from ADR-060, not taken from a run.

## Files read (`HEADER_COUPLING`)

| Unit | Reads |
|---|---|
| `a.c` | `tagged.h`, `util.h`, `config.h` (through `util.h`) |
| `b.c` | `config.h`, `vendor.h` (outside the root, not analyzed) |
| `c.c` | `tagged.h`, `util.h`, `config.h` |
| `bad.c` (`q`) | `util.h`, `config.h` |

`HEADER_COUPLING` counts the units of the profile that read the file, its own unit left
out:

- `p`: `config.h` 3 (`a.c`, `b.c`, `c.c`), `util.h` 2, `tagged.h` 2, each `.c` 0 (only its
  own unit reads it); `bad.c` is read by no unit of `p` and no unit of `p` failed, so
  `missing_build_profile`.
- `q`: `c.c` is read by no unit of `q`, so `missing_build_profile` (checked first, as for
  `INCLUDE_FAN_IN`; ADR-060 supplement); every other file was read, and `bad.c` failed, so
  `frontend_error` (a failed unit may stop before reading a file, so no count is known).

## Macro references (`MACRO_COUPLING`)

A reference is the position of an expanded macro's name token (ADR-026), `#if`/`#elif`
expressions and replacement lists included. It couples the file it is written in to the
file holding the definition, when that is another analyzed file.

| Written in | References → definition's file | Other files |
|---|---|---|
| `a.c` | `LEVEL` → `config.h` (body) | `config.h` = 1 |
| `b.c` | `LEVEL` → `config.h` (only in `#if LEVEL > 1`); `EXTRA` (`-D`), `VENDOR` (outside the root) and `__LINE__` (builtin) are no definition entities | `config.h` = 1 |
| `c.c` | `LIMIT` → `util.h`, `SCALE` → `config.h` | 2 |
| `config.h` | `LEVEL` in `SCALE`'s replacement list → `config.h` itself | 0 |
| `util.h` | `LEVEL` (`#if`) → `config.h`; `LIMIT` → `util.h` itself; `SCALE` in `LIMIT`'s replacement list → `config.h` | `config.h` = 1 |
| `tagged.h` | `TAG` → `a.c` in the unit of `a.c`, → `c.c` in the unit of `c.c` (each defines it before the include) | differs per unit |

Availability is `FUNCTION_COUNT` E's: a `.c` is decided by its own unit, a header by every
unit that read it.

- `p`: `a.c` 1, `b.c` 1, `c.c` 2, `config.h` 0 (every unit sees no other file), `util.h` 1
  (both units see `config.h`), `tagged.h` `translation_unit_dependent` ({`a.c`} vs
  {`c.c`}), `bad.c` `missing_build_profile`.
- `q`: `a.c` 1, `b.c` 1 (their own units succeeded), `c.c` `missing_build_profile`,
  `bad.c` `frontend_error`, `config.h` and `util.h` `frontend_error` (`bad.c` read them),
  `tagged.h` 1 (only `a.c` reads it: {`a.c`}).

## `lcm report`

`--group-by file` gives each file's value as its `sum`; a `missing_build_profile` value
gives a `not_applicable` row (ADR-021's set rule), the others their reason.
`--group-by directory` is `unsupported_aggregation` (no group graph yet).
