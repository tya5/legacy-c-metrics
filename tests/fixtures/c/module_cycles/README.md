# ADR-057: `CIRCULAR_DEPENDENCY_COUNT` (`lcm report --group-by module`)

`lcm.toml` makes each directory a module, except `u/` (no module). Three profiles are
analyzed from this directory (`clang -I. -c FILE`, as `tests/module_cycles.rs` writes them):

- `a`: every `.c` file but `bad/bad.c`.
- `b`: the files of `a` but `call_b/b.c`.
- `c`: `inc_a/a.c`, `inc_b/b.c` and `bad/bad.c` (its `#include "missing.h"` has no file).

The edge of a module to another one comes from a file of the first module that, in the
profile, includes a file of the other (`include`), calls a function defined in it (`call`),
uses a function of it other than by a call (`address`) or a variable of it (`data`).

| Modules | Edges (a) | Count (a) |
|---|---|---|
| `inc_a`, `inc_b` | `inc_a/a.c` includes `inc_b/b.h`; `inc_b/b.c` includes `inc_a/a.h`: `inc_a`→`inc_b` and `inc_b`→`inc_a`, both `include` | 1 each |
| `call_a`, `call_b` | `ca` calls `cb` and `cb` calls `ca`: both `call` | 1 each |
| `x`, `y`, `z` | `rx` reads `vy` (`x`→`y`, `data`); `ptr = fz` in `y.c` (`y`→`z`, `address`); `fz` reads `vx` (`z`→`x`, `data`) | 2 each |
| `top`, `leaf` | `top/t.c` includes `leaf/l.h` and calls `lf`: `top`→`leaf` is `include` and `call`; `leaf` has no edge (its own include of `l.h` is inside the module) | 0 each |
| `p`, `q` (and `u`, in no module) | `fp`→`fu` (in `u/u.c`), `fu`→`fq`, `fq`→`fp`. `u/u.c` is in no module, so only `q`→`p` (`call`) is an edge | 0 each |
| `lone`, `bad` | no edge | 0 each |

A cycle's modules, ascending, are `cycle_modules` of each of its members (the module
included); a module with count 0 has `[]`.

Profile `b` has no `call_b/b.c` (`missing_build_profile`): the file is not compiled there, so
there is no edge `call_b`→`call_a`, and `cb` has no definition for `call_a` to call. Both modules
count 0 and nothing is `unknown`; the other counts are those of `a`. `bad` has no file in `a` or
`b` (`bad/bad.c` is `missing_build_profile` there), so it is a module of no edge: 0.

Profile `c` has `bad/bad.c` with `FUNCTION_COUNT` in E `not_available/missing_header`: an
edge of that file may be missed, so every module is `unknown/incomplete_dependency_graph`, with
no `cycle_modules` and no `edges`. The evidence counts files of the modules: in `c` 4 measured
(`inc_a/a.c`, `inc_b/b.c`, `inc_a/a.h`, `inc_b/b.h`), 1 `not_available` (`bad/bad.c`) and 11
excluded (`missing_build_profile`). In `a` they are 15 measured (12 sources and the headers
`inc_a/a.h`, `inc_b/b.h`, `leaf/l.h`) and 1 excluded (`bad/bad.c`); in `b`, 14 and 2.
