# ADR-056: the read record of a translation unit

`root/` is the `--root` and the compile directory. Each unit is compiled with
`clang -Ifirst -Iinc -I<absolute path of outside/> -c <file>`. Every value below is
derived by hand from ADR-056 and its supplement, not taken from a run.

## `main.c`: the questions about the fixture's paths

The driver's questions about the toolchain are recorded too, but depend on the host, so
the test checks only the fixture's files. A path below the root is relative to it; one
outside it is absolute. A path is kept as asked, `..` included (below a symlink `..` is
not the lexical parent): the driver looks for the command's `clang` in the compile
directory and asks for `../lib/<target>` next to it, recorded as that root-relative path.

| Path | Answer | Why |
|---|---|---|
| `.` | directory | the main file's directory |
| `first`, `inc`, `<outside>` | directory | the `-I` directories |
| `found.h` | missing | `#include "found.h"` looks in the including file's directory first |
| `first/found.h` | missing | an earlier search candidate |
| `inc/found.h` | file (hash), real path | found; every file read is also asked for its real path (the root's headers, ADR-024) |
| `first/wrap.h` | file (hash), real path | `#include <wrap.h>` does not look in the including file's directory |
| `inc/wrap.h` | file (hash), real path | `#include_next <wrap.h>` in `first/wrap.h` searches after `first` |
| `first/ext.h`, `inc/ext.h` | missing | `#include <ext.h>` before it reaches `<outside>` |
| `<outside>/ext.h` | file (hash), real path | outside the root: absolute |
| `present.h`, `first/present.h` | missing | `__has_include("present.h")` before it is found |
| `inc/present.h` | file (hash) | true; only its status is asked, its answer is still its content |
| `first/absent.h`, `inc/absent.h`, `<outside>/absent.h` | missing | `__has_include(<absent.h>)` is false |
| `main.c` | file (hash of the bytes the engine parsed) | the main file; it is not asked for its real path |

No question about a fixture path is a directory listing, so these values are the same on
every host. The driver lists directories of its own: Clang 18's Linux driver lists the GCC
installation directories (absolute paths outside the fixture), answered by the SHA-256 of
the entries' names, sorted bytewise, each followed by a NUL byte; the Darwin and Windows
drivers list none. The test checks that the record of `main.c` holds listings on Linux and
none elsewhere.

`environment` names each of `SDKROOT`, the six `*_DEPLOYMENT_TARGET` variables and
`SOURCE_DATE_EPOCH`, with its value, or null when it is not set (so a reader of the record
needs no list of its own). Nothing makes the unit uncacheable and no `__FILE__` is expanded.

## `date.c` and `where.c`

| File | `uncacheable` | Why |
|---|---|---|
| `date.c` | `date` | `__DATE__` is expanded |
| `where.c` | none | `__FILE__` is expanded; its value is the spelled path, which the cache key holds (the absolute root and compile directory), so there is no mark |
