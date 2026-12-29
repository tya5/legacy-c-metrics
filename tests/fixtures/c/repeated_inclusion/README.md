# ADR-083: a definition one translation unit reads several times

The directory is the `--root`. Every value below is derived by hand from the sources and the
ADRs, not taken from a run. Profile `p` is `clang -c` of every `.c` file but `link.c`; `q` is
`agree.c` only; `arm` is `link.c` for `arm-none-eabi`. The configuration is `isr_names = ["sec*"]`
and `banned_apis = ["leaf"]`; `p` has the stack evidence `su/`, written by hand.

A body whose braces are written at one place is one function, however often it is read. "Names"
are Clang's, in the order of the units (by path) and of the readings within one.

| Function | Read by | Names in `p` | `E_COMPLEXITY` in `p` |
|---|---|---|---|
| `same.inc` `NAME` | `other.c` once, `twice.c` twice | `third`, `first`, `second` | 2 (`if`) in every reading |
| `ext.inc` `NAME` | `names.c` twice | `ext_a`, `ext_b` | 1 |
| `differ.inc` `NAME` | `agree.c` once, `differ.c` twice | `agreed`, `plain`, `extra` | `inclusion_dependent`: `plain` is 2 (`if`), `extra` 4 (two `if`, the `&&` of `CHECK`) |
| `only.inc`, no S function (the head is the macro `HEAD`) | `only.c` twice | `made_a`, `made_b` | 1, one `effective_only` record named `made_a` |
| `self.c` `NAME` | `self.c` twice: it includes itself | `self_a`, `self_b` | 2 (`?:`) |

- `differ.inc` in `q`: `agree.c` alone reads it, without `EXTRA`: 2. A unit that reads it once
  and gives a value does not help in `p` (ADR-024: a unit without a value).
- Every function above has several names in `p`: `effective_name` is null and
  `inconsistent_effective_name` warns once per function. In `q`, `differ.inc` `NAME` has the one
  name `agreed`.
- `inclusion_dependent` warns once, at the first reading's definition: `E_COMPLEXITY` 2 and 4,
  and what else differs. `differ.c` reports it.
- Compiled by (ADR-058): each unit once, `differ.inc`: `agree.c`, `differ.c`.
- `FUNCTION_COUNT` in E of `differ.inc` is `inclusion_dependent` in `p` and 1 in `q`; of the other
  files 1 per function.

## Calls (ADR-046: the calls of the units, here of the readings, are summed)

| Function in `p` | Edges | `FAN_OUT` | `FAN_IN` | `CALL_CHAIN_DEPTH` |
|---|---|---|---|---|
| `leaf.c` `leaf` | none | 0 | 3 (`same.inc`, three readings) | 0 |
| `same.inc` `NAME` | `leaf` x3 | 1 | 3 (`first`, `second` from `run`; `third` from `call_b`) | 1 |
| `twice.c` `run` | `same.inc` `NAME` x2 | 1 | 0 | 2 |
| `ext.inc` `NAME` | none | 0 | 1 (`ext_b` from another unit: it binds by the second name) | 0 |
| `other.c` `call_b` | `ext.inc` `NAME` x1, `same.inc` `NAME` x1 | 2 | 0 | 2 |
| `differ.inc` `NAME` | none | `inclusion_dependent` | 3 (`plain`, `extra`, `agreed`) | `inclusion_dependent` |
| `only.inc` | none | 0 | 2 | 0 |

## What else a reading gives

- `same.inc` writes the volatile `reg` once, at 3:5: one access record of count 1 (the readings
  agree), not one per reading.
- `isr_names` `sec*` matches one of the names of `same.inc` `NAME`: it is a handler in `p`, evidence
  `name sec*` once, `ISR_COMPLEXITY` 2.
- `banned_apis`: the call of `leaf` at 5:16 is one finding (the most in one reading).
- `CHECK` (`differ.c`) controls 1 point in `extra` and 0 in `plain`: `M_CONTROL_CONTRIBUTION` is
  `inclusion_dependent`; it is referenced at one place (`M_REFERENCE_COUNT` 1).
- `PUBLIC_API_COUNT` of `ext.inc` is 1: one function, although it defines two names.
- Stack (ADR-074): `first` and `second` have the same line and both say 16: 16. `ext_a` says 8 and
  `ext_b` 24 in one input: `inclusion_dependent`.

## `link.inc` in `arm`

`one` has external linkage and an accepted interrupt attribute, `two` neither. Their E is 1 in both
readings, so E is 1 and `FUNCTION_COUNT` 1; `PUBLIC_API_COUNT`, `STATIC_FUNCTION_RATIO`,
`ISR_COMPLEXITY` and `ISR_COUNT` are `inclusion_dependent`, with one warning naming both.
