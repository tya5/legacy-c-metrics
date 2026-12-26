# ADR-044: `STATE_MUTATION_COUNT`, `POINTER_DEREFERENCE_COUNT`, `GLOBAL_ACCESS_COUNT` in E

The directory is the `--root`. One profile, `p`: `clang -c s.c` and `clang -c lost.c`.
Every value below is derived by hand from ADR-044, not taken from a run.

Rules: the three counts are taken over the expressions of the function's expanded AST
that the language evaluates (the tree of `E_COMPLEXITY`, statement expressions
included); macro expansions count like written code; the operand of `sizeof` is not
evaluated and counts nothing.

- Mutations: `=`, compound assignments, prefix and postfix `++`/`--`. A declaration
  with an initializer is no mutation.
- Dereferences: unary `*` (not on a pointer to a function: `(*fp)(x)` is the call
  `fp(x)`), `->`, a subscript of a pointer value (not of an array).
- Global accesses: each reference to a variable of file scope (`counter`, file
  `static` `hidden`, `extern` `shared`, block-scope `extern` `outside`); not a local
  `static`, a function or an enumeration constant.

| Function | Mutations | Dereferences | Global accesses | Why |
|---|---|---|---|---|
| `assigns` | **4** | 0 | 0 | `int b = a;` is a declaration; `c = b`, `c += 2`, `a++`, `--b` |
| `pointers` | **6** | **5** | 0 | six `v +=`; `*p`, `p[1]`, `arr[0]` (a parameter declared as an array is a pointer), `n->value`, `grid[0]` (`grid` points to `int[4]`); `local[2]`, the outer `[1]` of `grid[0][1]` and `"abc"[1]` subscript arrays |
| `calls` | 0 | **1** | 0 | `fp(1)` and `(*fp)(2)` call through a function pointer; `n->cb(3)` has one `->` |
| `globals` | **2** | 0 | **4** | `seen++` (a local `static`, no global access) and `counter = …`; `counter`, `hidden`, `shared`, `outside`; `LIMIT` is an enumeration constant, `sizeof(counter)` is not evaluated |
| `unevaluated` | 0 | 0 | 0 | everything is inside `sizeof` |
| `macros` | **3** | **3** | **1** | `SET`: `->` and `=`; `BUMP(counter)`: `++` and `counter`; `ZERO`: `*` and `=`; `TAKE` is a statement expression whose `*` counts and whose `int _t = …` is a declaration, as is `int t = …` |
| `lost.c` `lost` | `not_available` / `missing_header` | same | same | the unit misses a header, so E is withheld as for `E_COMPLEXITY` |
