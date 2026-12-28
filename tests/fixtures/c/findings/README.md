# ADR-069: findings of the rules

The directory is the `--root`. Three profiles: `p` is `clang -c` of `a.c`, `b.c` and `bad.c`; `e` is
`clang -Werror -c a.c`; `n` is `clang -w -c a.c`. Every value below is derived by hand from ADR-069
(outside macros the positions are those Clang itself reports: `clang -fsyntax-only` on `a.c` prints
each Clang warning below at the line and column given), not taken from a run. The banned list is
`gets`, `strcpy`, `sprintf`.

A finding is one call of a banned name (position of the call; inside a macro expansion the position of
the expansion and the outermost macro's name) or one warning of the eleven Clang options, with its
function (`-` outside a function). The calls and warnings are the same in `p`, `e` and `n`: the
command's `-Werror` and `-w` change nothing. Positions are `line:column` (columns count from 1).

## `a.c` (checked in `p`, `e`, `n`)

| Position | Rule | Macro | Function | Why |
|---|---|---|---|---|
| 11:3 | `lcm:banned-api` | - | `banned` | `gets(buf);` |
| 12:3 | `lcm:banned-api` | - | `banned` | `strcpy(buf, src);` |
| 13:3 | `lcm:banned-api` | `READ` | `banned` | `READ(buf)` expands to `gets(buf)`; the position is the macro's |
| 14:3 | `lcm:banned-api` | - | `banned` | `sprintf(buf, "x");` |
| 26:7 | `clang:-Wsometimes-uninitialized` | - | `uninit` | `y` is set only when `c` |
| 27:10 | `clang:-Wuninitialized` | - | `uninit` | `x` is read and never set |
| 31:15 | `clang:-Wformat` | - | `formats` | `"%d"` with a string |
| 32:9 | `clang:-Wformat-security` | - | `formats` | a format that is not a literal |
| 33:18 | `clang:-Wformat-extra-args` | - | `formats` | `"%d"` with two arguments |
| 34:14 | `clang:-Wformat-insufficient-args` | - | `formats` | `"%d %d"` with one |
| 35:3 | `clang:-Wformat` | `SHOW` | `formats` | `SHOW("s")` expands to the call of line 31's kind; the position is the macro's |
| 41:3 | `clang:-Warray-bounds` | - | `bounds` | `a[5]` of `int a[4]` |
| 46:8 | `clang:-Wnonnull` | - | `nulls` | `need(0)`, `need` is `nonnull(1)` |
| 52:9 | `clang:-Wformat-security` | - | `pragmas` | like 32:9; the `#pragma GCC diagnostic error` before it makes it no error |
| 53:15 | `clang:-Wformat` | - | `pragmas` | like 31:15; the `#pragma GCC diagnostic ignored` before it does not hide it |

Not findings: `via_pointer` takes `gets` as a value (no call) and calls through `fp` (not a direct call);
`in_header(buf)` (line 15) calls a function that is not banned. Every finding has severity `warning`;
`edition` is `1` for `lcm` and Clang's version for `clang`. The warnings are no diagnostics: `a.c` is
`complete` and the envelope's only diagnostic is `bad.c`'s syntax error.

## `h.h` (read by `a.c` and `b.c` in `p`, by `a.c` in `e` and `n`)

One finding in each profile: 4:3 `lcm:banned-api`, function `in_header` (`gets(buf)`). In `p` two units
read it and report the same finding: it is recorded once.

## What was checked (`findings_availability`)

| File | `p` | `e` | `n` |
|---|---|---|---|
| `a.c` | available | available | available |
| `b.c` | available (no findings) | `not_available/missing_build_profile` | the same |
| `bad.c` | `not_available/frontend_error` | `not_available/missing_build_profile` | the same |
| `h.h` | available | available | available |

`bad.c` calls `gets` but fails to compile (`gets(buf)` lacks its `;`): its `FUNCTION_COUNT` in E is
unavailable, so the call is not recorded and the file is not read as having no findings. `b.c` has no
entry in `e` and `n`.

## Exclusions

With, in this order, 0: `lcm:banned-api` for `h.h` ("legacy header"), 1: `clang:-Wformat-security`
for `a.c` ("the caller checks the format") and 2: `lcm:banned-api` for `h.h` and `a.c` ("second"):
no finding is removed; `a.c`'s four banned-API findings carry exclusion 2, its 32:9 and 52:9 findings exclusion 1,
`h.h`'s finding exclusion 0 (the first of the two that cover it); every other finding has no suppression.

Without a `[rules]` table there is no banned name: only the eleven Clang findings of `a.c` per profile and
none in `h.h`.
