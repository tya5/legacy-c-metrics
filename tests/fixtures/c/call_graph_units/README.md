# ADR-046: the edges of a header function, summed across the units that read it

The directory is the `--root`. `hdr.h` is read by `u1.c`, `u2.c` and `u3.c` (profile `p`: `l.c`, `u1.c` compiled with `-DVARIANT_A`, `u2.c`, `u3.c`; profile `q`: `l.c`,
`u2.c`, `u3.c`, so `u1.c` has no unit in `q`). Values are derived by hand from ADR-046 ("the edges of
a header function are summed across units"), not taken from a run.

| Function | Edges in `p` | Why |
|---|---|---|
| `viaheader` | `leaf` ×6 | two calls in each of three units: 2 + 2 + 2 |
| `pick` | `leaf` ×1, `other` ×2 | `u1.c` selects the `leaf` arm; `u2.c` and `u3.c` select the `other` arm |
| `u1`, `u2`, `u3` | `viaheader` ×1, `pick` ×1 | |
| `leaf`, `other` | none | |

`FAN_OUT`: `viaheader` 1, `pick` 2, `u1`..`u3` 2, `leaf` and `other` 0.
`FAN_IN`: `viaheader` 3 and `pick` 3 (one call from each unit's function), `leaf` 7 (6 + 1),
`other` 2, `u1`..`u3` 0.

In `q` only `u2.c` and `u3.c` read `hdr.h`: `viaheader` has `leaf` ×4 (2 + 2) and `pick` has `other`
×2 (one `other` call in each unit); `FAN_OUT`: `viaheader` 1, `pick` 1; `FAN_IN`: `viaheader` 2,
`pick` 2, `leaf` 4, `other` 2. `u1` has no edges in `q` (no unit).
