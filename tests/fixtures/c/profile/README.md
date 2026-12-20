# Internal PPCallbacks fixture (issue #14, ADR-003/005/006/010)

All source is synthetic. Each request observes one C/gnu17 translation unit
with the explicit target `x86_64-unknown-linux-gnu`, from a VFS snapshot only.
The virtual working directory is `/project` or a subdirectory. It is the base of the relative `first` and `second`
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
- Relative missing `choice.h` and an absolute include of a real host-only
  `choice.h` both fail in VFS. In the absolute-path positive control,
  `/project/first/choice.h` (with the virtual drive on Windows) resolves from
  the snapshot. ABI status is success, `missing_header` points to [1,10], and
  only the profile is partial for missing headers. A distinct host `main.c`
  is read by source-only mode but not profile mode; removing virtual main is
  an input error. These tests never create a host `/project`.
- With `#define F(x) x`, `#define FN F`, and `int x = FN(1);`, the spelling
  endpoints of `F(1)` are in the same file but different contexts. The range
  is null, while the immediate caller `FN` remains [3,9]–[3,10].

These are callback observations, not a token-to-AST graph, trace coverage
metric, or representation of unobserved inactive source.
