# ADR-090: every C node has an evaluation rule (Issue #92)

`a.c` is analyzed with `clang -std=gnu11`. `E_COMPLEXITY` is 1 plus the points
(`if`, `?:`, `&&`, `||`) of what is evaluated. Derived by hand:

| function | points | E |
|---|---|---|
| `plain` | `if` | 2 |
| `typeof_decl`, `typeof_type`, `typeof_cast` | `if`; `typeof` of a fixed-size type evaluates nothing | 2 |
| `max_macro` | `if`, the `?:` of `MAX` (the `typeof` operands are not evaluated) | 3 |
| `auto_type` | `if` | 2 |
| `atomic_load` | `if` (`__atomic_load_n` itself is no point) | 2 |
| `func_name` | `?:` (`__func__` and `__builtin_LINE` evaluate nothing) | 2 |
| `compatible` | the outer `?:`; the one in the type of `__builtin_types_compatible_p` is not evaluated | 2 |
| `chosen` | the `?:` of the chosen operand; the other one's `&&` and `\|\|` are not evaluated | 2 |
| `atomic_type` | `?:` | 2 |
| `complex_type` | `?:` | 2 |
| `typeof_plain` | none: the `?:` and `&&` are in an unevaluated `typeof` | 1 |
| `typeof_sized` | the `?:` in `typeof`: the type is variably modified, so it is evaluated | 2 |
| `elements` | `?:` (a `vector_size` type has no point; `__builtin_vectorelements` evaluates nothing) | 2 |
| `sized` | none | 1 |

`sized` has `EXIT_POINT_COUNT` 2 (ADR-061): its `return`, and `die()`, which is
evaluated because the operand of `sizeof` is variably modified.
