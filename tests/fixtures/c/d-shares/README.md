# D_MACRO_SHARE and D_CONDITION_SHARE (ADR-053)

Analyzed by `crates/lcm-cli/tests/d_shares.rs` with `--root` this directory and two build
profiles: `p` (the units `shares.c`, `broken.c`) and `q` (`shares.c` with `-DA`). The values are derived by hand from ADR-002 (what `E_COMPLEXITY`,
`E_MACRO_BODY` and `E_CONDITIONAL_ACTIVE_COUNT` count) and ADR-053, not taken from a run.

Per function the shares are `E_MACRO_BODY / E_COMPLEXITY` and
`E_CONDITIONAL_ACTIVE_COUNT / E_COMPLEXITY` of the same profile. The reference point of a
function (1) counts in `E_COMPLEXITY`; it is in `E_CONDITIONAL_ACTIVE_COUNT` only when the
function definition itself is inside a selected conditional arm. The `if` that `CHECK` writes
is a macro-body point; a point inside a selected `#if A` arm is a conditional point; a point
can be both (`both` in `q`).

| function | `p` (E, macro, cond) | `q` (E, macro, cond) | derivation |
|---|---|---|---|
| `plain` | 2, 0, 0 | 2, 0, 0 | reference point and the written `if`; no macro, no arm |
| `checked` | 2, 1, 0 | 2, 1, 0 | reference point and the `if` of `CHECK` (macro body) |
| `armed` | 2, 1, 0 | 3, 1, 1 | `p`: the `#if A` arm is skipped, so reference point and `CHECK`'s `if`. `q`: also the written `if (x > 5)`, a conditional point |
| `guarded` | not in `p` | 2, 0, 2 | the whole definition is in `#if A`: its reference point and its `if` are both conditional points |
| `both` | 1, 0, 0 | 2, 1, 1 | `q`: `CHECK(x)` is in the selected arm, so its `if` is a macro-body point and a conditional point (the two shares overlap) |

`guarded` has no number in `p` (a function the profile does not compile: both shares take the
availability of its `E_COMPLEXITY` there); the shares of `plain`..`both` are the two ratios above, e.g. `armed` in `q` is
`1/3` and `1/3`.

## Functions with no E

`broken.c` includes `missing_header.h`, which does not exist, so `broken_fn` has no E in `p`: both
shares take the availability of `E_COMPLEXITY` (`not_available`, `missing_header`). In `q` the file is
not a unit: `missing_build_profile`. Both shares are a function's values only (no file value;
`E_COMPLEXITY` is at least 1 for a function, so a zero denominator does not arise there).

## `lcm report`

A file has no value of its own: `--group-by file --metric D_MACRO_SHARE,D_CONDITION_SHARE`
recomputes the ratio from the summed numerators and denominators of its functions (ADR-040).

| profile | sum `E_COMPLEXITY` | sum `E_MACRO_BODY` | sum `E_CONDITIONAL_ACTIVE_COUNT` | `D_MACRO_SHARE` | `D_CONDITION_SHARE` |
|---|---|---|---|---|---|
| `p` | 2+2+2+1 = 7 | 0+1+1+0 = 2 | 0 | 2/7 | 0/7 = 0 |
| `q` | 2+2+3+2+2 = 11 | 0+1+1+0+1 = 3 | 0+0+1+2+1 = 4 | 3/11 | 4/11 |
