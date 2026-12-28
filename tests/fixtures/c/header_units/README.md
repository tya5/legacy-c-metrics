# ADR-024/058: the values of a header function that several units read

The directory is the `--root`. `hw.h` has one function, `hw` (`x ? x + 1 : 2`: E_COMPLEXITY 2).
`w1.c` and `w2.c` (profile `p`) include it and compile; `bad1.c` (a missing header after
`hw.h`: `missing_header`) and `bad2.c` (a syntax error: `frontend_error`) include it and fail
(profile `x`). Values are derived by hand, not taken from a run.

| Profile | `hw`'s E_COMPLEXITY | Why |
|---|---|---|
| `p` | 2 | both units that compiled it give 2 |
| `x`, `bad1.c` before `bad2.c` | unavailable, `missing_header` | every unit that read `hw.h` failed; the first in input order decides the reason |
| `x`, `bad2.c` before `bad1.c` | unavailable, `frontend_error` | same, the other way round |

`translation_units` of `hw` lists, per profile, the units that read the header (the analysis
order in `p`, by path in the output): `w1.c`, `w2.c` in `p`; `bad1.c`, `bad2.c` in `x`.
The output does not depend on `--jobs`.
