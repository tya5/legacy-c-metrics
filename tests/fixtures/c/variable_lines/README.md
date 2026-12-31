# ADR-109: the lines that use a variable

`src/` is the `--root`; `sdk/` is outside it. The profile `p` compiles `uses.c` and `other.c`, and
`excluded.inc` is in `[analysis] exclude`. Every value is derived by hand from ADR-109, not taken
from a run. The rule: the line where the name is written, with no macro; for a name out of a
replacement list or `##`, the line of the first macro name written in a file, going back through the
expansions, with that macro.

## `lcm impact --variable count`

| Code | Uses | Why |
|---|---|---|
| initializer of `where` | `uses.c:5` address | |
| `direct` | `uses.c:19` write; `uses.c:20` read, write; `uses.c:21` read | the two reads of line 20 are one |
| `argument` | `uses.c:25` read | the name is written there, inside two calls |
| `replaced` | `uses.c:29` read, `GET` | the name is in the replacement list |
| `nested` | `uses.c:33` read, `OUTER` | `GET` is in a replacement list, `OUTER` in the file |
| `in_argument` | `uses.c:38` read, `GET` | `GET` is written in the argument of `CHECK` (line 37), which has nothing to do with the variable |
| `pasted` | `uses.c:47` read, `JOIN` | `count` is written nowhere on the line |
| `several_lines` | `uses.c:51` read, `ADD`; `uses.c:53` read | one from the list of `ADD`, one from its argument two lines below |
| `included` | `part.inc:1` read, `GET`; `part.inc:2` read | an analyzed file, not that of the function |
| | `part.inc:3` read | `outside.inc` is not analyzed; `part.inc` is the first analyzed file on the way back |
| | `uses.c:59` read | `outside.inc` again, from `uses.c`; no macro on an `#include` line |
| | `uses.c:60` read | `excluded.inc` is not analyzed |
| | `deep.inc:1` read | analyzed, though `excluded.inc` includes it |
| `local_static` | `uses.c:65` address | the initializer of a local `static` belongs to the function |

## `lcm impact --variable table`

`by_name` | `uses.c:43` read, `AT`: only the name `AT` is written, in the argument of `APPLY` (line 42),
whose replacement list calls it.

## The header function `read_mode` (`shared.h`)

`uses.c` reads line 8 (`MODE`), `other.c` defines `OTHER` and reads line 6. The use is one, its places
are both.

## `lcm impact --function set_mode`

- `caller`: `other`, without uses.
- `mode`: `read_mode` as above; `swap_mode` at `other.c:11` read, `other.c:12` write. The write in
  `set_mode` (line 7) is on the side of the changed function and is not shown.
