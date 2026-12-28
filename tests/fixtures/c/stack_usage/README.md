# ADR-074: the stack estimate from `.su` files

Every value below is derived by hand from ADR-074, not taken from a run. The `.su` files are
written by hand: `path:line[:column]:function<TAB>bytes<TAB>kind`. The test
(`crates/lcm-cli/tests/stack_usage.rs`) copies this directory to a temporary root and runs
three build profiles over it:

- `debug`: the compiler ran in the root; `main.c arms.c t1.c t2.c u1.c(-DMODE=1) u2.c(-DMODE=0)
  only_debug.c abs.c gen/skipped.c`; `stack_usage` is `su/debug` (the test adds `su/debug/abs.su`,
  which names `abs.c` by its absolute path); the configuration excludes `gen/**`.
- `release`: the compiler ran in `build/`, so its files and its `.su` paths are `../main.c`, ...;
  `main.c arms.c(-DFAST) t1.c t2.c`; `stack_usage` is `su/release`.
- `bare`: `main.c` only, with no `stack_usage`.

A value is, in this order: E_COMPLEXITY's availability and reason when E has no value (a skipped
`#if` arm is `not_applicable`, a file the profile does not build is `not_available/missing_build_profile`);
`not_available/missing_evidence` when the profile has no `stack_usage` or no line is for the function;
`unknown/unbounded_dynamic_stack` for a `dynamic` line; `unknown/translation_unit_dependent` when
the lines of a header function disagree; otherwise the bytes (`static`, `dynamic,bounded`).

## Functions

| Function | `debug` | `release` | `bare` |
|---|---|---|---|
| `main.c` `leaf` (1) | 16 (`main.su` line 1) | 24 | `missing_evidence` |
| `fixed` (2) | 32 | 40 (`dynamic,bounded` is the number) | `missing_evidence` |
| `vla` (3) | `unbounded_dynamic_stack` (`dynamic`) | 56 | `missing_evidence` |
| `bounded` (4) | 64 (`dynamic,bounded`) | `missing_evidence` (no line) | `missing_evidence` |
| `nosu` (5) | `missing_evidence` (no line) | `missing_evidence` | `missing_evidence` |
| `arms.c` `pick` (2, `#ifdef FAST`) | `not_applicable` (arm skipped) | 40 | `missing_build_profile` |
| `pick` (4, `#else`) | 24 (the line's 4 is in this one's head, 4..4) | `not_applicable` | `missing_build_profile` |
| `use_pick` (6) | 16 | 16 | `missing_build_profile` |
| `h.h` `twice` (1), read by `t1.c` and `t2.c` | 16: both units say 16 | `missing_evidence` (no line) | `missing_build_profile` |
| `scale` (2) | `translation_unit_dependent`: 24 and 32 | 24: both units say 24 | `missing_build_profile` |
| `t1.c` `t1`, `t2.c` `t2` | 16 | 16 | `missing_build_profile` |
| `abs.c` `absfn` | 48 (absolute path) | `missing_build_profile` | `missing_build_profile` |
| `only_debug.c` `solo` | 8 | `missing_build_profile` | `missing_build_profile` |
| `u1.c` `u1`, `u2.c` `u2` | 16 | `missing_build_profile` | `missing_build_profile` |
| `harm.h` `get` (2, `#if MODE`) | 16: only `u1.su` has line 2 | not built | not built |
| `get` (4, `#else`) | 32: only `u2.su` has line 4 | not built | not built |

`get` is two functions of one name in one profile (two units read different arms), told apart by
the line: 2 is in the head of the first, 4 in the head of the second.

## Evidence inputs

The ids follow the profiles' order and, within one, the recorded path. `debug`: `abs.su` 0,
`arms.su` 1, `extra.su` 2, `main.su` 3, `only_debug.su` 4, `t1.su` 5, `t2.su` 6, `u1.su` 7, `u2.su` 8;
`release`: `arms.su` 9, `main.su` 10, `t1.su` 11, `t2.su` 12. A value made from lines has
`estimated: true` and the ids of the inputs of its lines (`twice` in `debug`: 5 and 6).

`unmatched_lines`: `extra.su` has 2 (a system header's inline function outside the root, and a line of
the excluded `gen/skipped.c`), `main.su` of `debug` has 1 (`ghost`, which no function is called); the
others 0.
