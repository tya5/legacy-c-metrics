# Internal PPCallbacks fixture (issue #14, ADR-003/005/006/010)

All source is synthetic. Each request observes one C/gnu17 translation unit
with the explicit target `x86_64-unknown-linux-gnu`, from a VFS snapshot only.
The project directory is the base of the relative `first` and `second`
include roots, and of `main.c`. `#include <choice.h>` at [1,1] resolves to
`first/choice.h` in that order; it resolves to `second/choice.h` in reverse.

- `ENABLE=1` gives `#if` at [2,2] = true. The physical `OUTER` call in
  `main.c` spans [3,14]–[3,21]. In `first/choice.h` the names in the
  definitions are `OUTER` at [2,9] and `INNER` at [1,9]. The spelling of the
  nested call `INNER(x)` spans [2,18]–[2,25] in OUTER's replacement text;
  its immediate caller range is the main-file OUTER range. Positions come
  from Clang SourceManager, not callback order. `ENABLE` is from an explicit
  command-line-style define, not a file; `__LINE__` is builtin.
- `ENABLE=0` gives false and no OUTER/INNER expansion. With reversed include
  order and `ENABLE=1`, OUTER's definition starts at [1,9] of `second/choice.h`
  and it does not expand INNER. A prepended `#line` changes presumed position,
  but moves the physical condition and invocation by exactly one line.
- The disk-only source pass has LOC=6 and (branches, elifs, depth, complexity)
  = (1,0,1,2). Profile results retain the same hash and S/P values for equal
  bytes, regardless of which profile observations are available.
- The negative test writes a different `main.c` and a header to the host FS
  under the same names as in the virtual directory. Neither is taken from the
  host: profile S/P uses the six virtual main lines, `choice.h` is unresolved,
  and `missing_header` points to [1,10]. ABI status is success, only the
  profile is partial. Removing virtual `main.c` is an input error even if the
  host main exists. The source-only ABI path still reads the host main.

These are callback observations, not a token-to-AST graph, trace coverage
metric, or representation of unobserved inactive source.
