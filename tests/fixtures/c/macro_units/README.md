# ADR-026/029/032: the macro values of a header read by several units

The directory is the `--root`. `mh.h` is read by `u1.c` and `u2.c` (profile `p`; `u1.c` is
compiled with `-DEXTRA=1`, `u2.c` with `-DEXTRA=(1+2)`), and by `bad1.c` (a missing header,
`missing_header`) and `bad2.c` (a syntax error, `frontend_error`) in profile `x`. Values are
derived by hand, not taken from a run.

## Profile `p` (`mh.h`)

| Definition | `M_REFERENCE_COUNT` | Expansion | Why |
|---|---|---|---|
| `TWICE` | 3 | tokens, ratio and depth `translation_unit_dependent` | the references are the union over the units: the call in `hv` (one position in `mh.h`, the same in both units), `u1.c`'s and `u2.c`'s own; at the call in `hv` the units give different expansions (`TWICE(1)` against `TWICE((1+2))`), which the second unit shows |
| `ONCE` | 3 | tokens 21, ratio 21/12, depth 1 | three source call positions with the same expansion in both units (`((x)+1)` is 7 tokens, `ONCE(x)` is 4 written): the position in `hv` counts once, however many units read it |
| `NEVER` | 0 | | referenced by no unit |

`mh.h`'s `M_UNUSED_COUNT` is 1 (`NEVER`): `EXTRA`'s arm is skipped by every unit (`-DEXTRA`), and
`MH_H` is tested.

## Profile `x`

Every unit that read `mh.h` failed, so each definition's values are unavailable with the reason of
the first such unit in input order: `bad1.c` first gives `missing_header`, `bad2.c` first gives
`frontend_error`.
