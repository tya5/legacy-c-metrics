# ADR-085: file-scope variables

The directory is the `--root`. Profile `p` is `clang -c` of `one.c`, `two.c` and `three.c`;
`q` is `one.c`, `two.c` and `broken.c`. `uses.c` is analyzed alone. Every value is derived by
hand from ADR-055, ADR-085 and its supplements, not taken from a run.

## `uses.c`

Each function's name says the use it makes (`read_`, `write_`, `update_`, `const_`, `address_`,
`none_`); the tables of the test list all of them. The ones that are not plain:

- `read_pointee`, `write_pointee`: only the pointer `q` is read; what it points to is no variable.
- `write_offset`, `write_again`, `write_arrow`, `write_volatile`: the address comes back to the
  variable through `*` or `->`, over a type that differs in qualifiers only.
- `address_changed`: it comes back as a `char`, so it does not count as the variable.
- `address_uncast`: the last type is a pointer to a type without `const`.
- `address_static`: the initializer of a local `static` belongs to the function; `base` itself is no
  file-scope variable.
- `asm_output`, `asm_both`, `asm_memory`: `write`, `read_write`, `read`.
- `local_extern`: `out` is a file-scope variable that no analyzed file defines (`external`).

## References of the project

| File | Function | Variable | `p` | `q` |
|---|---|---|---|---|
| `one.c` | `one_set` | `state` | write → `one.c` | same |
| `one.c` | `one_set` | `total` | write → `one.c` | same |
| `one.c` | `one_get` | `state` | read → `one.c` | same |
| `one.c` | `one_get` | `twin` | read → `one.c` (the unit's own) | same |
| `shared.h` | `shared_bump` | `shared` | read_write → `shared.h` | same |
| `shared.h` | `peek` | `total` | read → `one.c` (the unit of `one.c`) | same |
| `shared.h` | `peek` | `shared` | read → `shared.h` (the unit of `two.c`) | same |
| `two.c` | `two_get` | `state` | read → `two.c` | same |
| `two.c` | `two_get` | `total` | read → `one.c` | same |
| `two.c` | `two_get` | `shared` | read → `shared.h` | same |
| `three.c` | initializer of `watch` | `total` | address → `one.c` | not compiled |
| `three.c` | `three_get` | `twin` | read, `ambiguous` (`one.c`, `two.c`) | not compiled |
| `three.c` | `three_get` | `missing` | read, `external` | not compiled |
| `three.c` | `three_set` | `total` | write → `one.c` | not compiled |

`broken.c` has none: its header is missing, so its E is not available.

## Values (`VARIABLE_FUNCTION_COUNT`, `VARIABLE_FILE_COUNT`, `VARIABLE_WRITER_FILE_COUNT`)

| Variable | `p` | `q` | Why |
|---|---|---|---|
| `one.c:state` | 2, 1, 1 | 2, 1, 1 | internal: `broken.c` cannot use it |
| `one.c:total` | 4, 4, 2 | `incomplete_symbol_references` | `p`: `one_set`, `peek`, `two_get`, `three_set`; written in `one.c`, `three.c`. `q`: `broken.c` may use it |
| `one.c:twin`, `two.c:twin` | `ambiguous_definition` | `incomplete_symbol_references` | in `q` nothing refers to it ambiguously |
| `two.c:state` | 1, 1, 0 | 1, 1, 0 | another variable than `one.c`'s |
| `shared.h:shared` | 3, 2, 1 | 3, 2, 1 | `shared_bump`, `peek`, `two_get`; two units read it, so it is `copied` |
| `three.c:watch`, `three.c:hook` | 0, 0, 0 | `missing_build_profile` | nothing names them |

## `lcm impact --function one_set`

`one_set` writes `state` and `total`.

- `caller`: `run` (`two.c`).
- `state`: `one_get`. `total`: `peek`, the initializer in `three.c` (`p`), `two_get`. `three_set` only
  writes `total`, so the change does not reach it.
- Limits: in `p` the initializer takes the address of `total`, and `three.c` holds `one_set` in
  `hook`; in `q` `broken.c` is analyzed in part.

## The macro that makes a name (ADR-095): `macros.c`, `made.h`, `zeta.c`, `alpha.c`

| Variable | `macro` | Why |
|---|---|---|
| `specifier` | null | the macro gives only `static` |
| `passed`, `declarator` | `DEFINE`, `NAME_OF` | the name is an argument |
| `g_pasted` | `STATE` | made with `##` |
| `nested`, `g_nested` | `BOTH` | `DEFINE` and `STATE` are expanded inside `BOTH` |
| `argument` | `DEFINE` | `NAME_OF` is expanded inside the argument of `DEFINE` |
| `fixed` | `FIXED` | the macro is the name |
| `made.h`: `shared_name` | null with `macros.c` alone; `ALPHA` with `zeta.c` and `alpha.c` too | no macro in `macros.c`; `ALPHA` is before `ZETA` by bytes |
