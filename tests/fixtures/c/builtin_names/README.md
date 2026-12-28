# ADR-069 supplement: names of Clang's builtin functions

The directory is the `--root`; one profile `p`, `clang -c a.c`. Every value below is derived by hand
from the ADR-069 supplement, ADR-046 and ADR-067, not taken from a run. The configuration is
`banned_apis = ["memcpy", "strcpy", "gets"]` and `blocking_apis = ["memset"]`.

A name in a list is matched against the direct calls the engine reports, Clang's `__builtin_`
functions included: a callee `__builtin_X` or `__builtin___X_chk` is the name `X` (the way a
`_FORTIFY_SOURCE` header, which turns `strcpy` into `__builtin___strcpy_chk`, calls it). The call
graph (ADR-046: `FAN_OUT`, `FAN_IN`, the edges) still leaves `__builtin_` calls out.

## `copies`

| Line | Call | Matched name | Why |
|---|---|---|---|
| 7 | `strcpy(buf, src)` | `strcpy` | the macro of line 4 expands to `__builtin___strcpy_chk(...)`; the position is the macro's (7:3), macro `strcpy`; the `__builtin_object_size` in its arguments is the name `object_size` |
| 8 | `__builtin_memcpy(...)` | `memcpy` | a direct call of a builtin |
| 9 | `gets(buf)` | `gets` | a function that is no builtin: counted by its own name, as before |
| 10 | `__builtin_memset(...)` | `memset` | |

Banned-API findings of `copies`: 7:3 (macro `strcpy`), 8:3 and 9:3; the call of line 10 is not banned.
`BLOCKING_CALL_COUNT` = 1 (`memset`), `HEAP_API_COUNT` = 0, `FAN_OUT` = 1 (only `gets`, an
`external` edge; the builtins are no edges).

## `heap`

`__builtin_malloc(n)` is `malloc` and `__builtin_free(p)` is `free`: `HEAP_API_COUNT` = 2 (the standard
list), `BLOCKING_CALL_COUNT` = 0, `FAN_OUT` = 0, and no finding.
