# ADR-086: the variables by the work to have fewer of them

The directory is the `--root`. Every value is derived by hand from ADR-086 and its supplement, not
taken from a run. `lcm.toml` puts `a.c` in the module `main`, `b.c` and `c.c` in `other`, and names the
interrupt handlers `*_IRQHandler`.

## The kinds: `a.c`, `b.c`, `c.c`, `m1.c`, `m2.c`

| Variable | Uses | `kind` | Also true, but later in the order |
|---|---|---|---|
| `limit` | read in `a.c` | `constant` | `never_written` |
| `spare` | none | `constant` | `unreferenced` |
| `two_writers` | written in `a.c`, `b.c`, read in `b.c` | `multiple_writer_files` | |
| `kept_two` | written in `a.c`, `b.c`; `used` | `multiple_writer_files` | `undetermined` (`kept`) |
| `copied` (`copied.h`) | written in `a.c`, `b.c`, `copied.h`; a copy in each unit | `undetermined` (`copied`) | the writers are of different objects |
| `dup` (`a.c` and `b.c`) | `c.c` reads one of the two | `undetermined` (`ambiguous_definition`) | |
| `kept_only` | none; `used` | `undetermined` (`kept`) | `unreferenced` |
| `mode` (`mode.h`) | none; `volatile` in `m1.c` only | `undetermined` (`translation_unit_dependent`) | `unreferenced` |
| `unused`, `from_init_at` | none | `unreferenced` | `never_written` |
| `table` | read in `a.c`, `b.c` | `never_written` | |
| `read_once` | read in `get_a` | `never_written` | `single_function` |
| `log_only` | written in `log_a` | `never_read` | `single_function` |
| `out` | written in `log_a`; `volatile` | `single_function` | not `never_read`: something outside may read it |
| `once` | written and read in `once_a` | `single_function` | `single_file` |
| `once_static` | the same, `static` | `single_function` | `file_private` |
| `private_state` | `local_set`, `local_get`; `static` | `file_private` | `single_file` |
| `local_use` | `local_set`, `local_get` | `single_file` | `single_writer_file` |
| `local_address` | address in `pass_a`, read in `touch` | `single_file` | `writer_unknown` |
| `from_init` | address in an initializer, read in `touch` | `single_file` | not `single_function`: the initializer |
| `owned` | written in `a.c`, read in `a.c`, `b.c` | `single_writer_file` | |
| `passed` | address in `a.c`, read in `b.c` | `writer_unknown` (`address`) | |
| `port` | read in `a.c`, `b.c`; `volatile` | `writer_unknown` (`volatile_without_write`) | not `never_written` |
| `reg` | address in `a.c`, read in `b.c`; `volatile` | `writer_unknown` (both) | |

25 variables. `missing` is a name without a definition (`external_names` 1).

The groups (ADR-095): `["a.c"]` 9 variables, `["a.c","b.c"]` 7, `["a.c","b.c","copied.h"]` 1. The 6 without a
use are in none, nor are `limit` (`constant`) and `private_state` (`file_private`), which need no change.
An ID is `printf '%s' '["a.c"]' | shasum -a 256 | cut -c1-12`.

## Profiles that do not agree

- `fail.c`: with `-DBROKEN` its header is missing. `fixed` may not be `const` there and `alone` may be used
  there, so both are `undetermined` (`incomplete_symbol_references`).
- `linkage.c`: `level` is `static` without `-DHOST`. In that profile alone it is `file_private`; with the other
  too it is `single_file` and `internal_linkage` is null.

## `isr_shared`: `isr.c`, `flag.h` and the handlers

The interrupt side is `UART_IRQHandler`, `count_hit`, `common_use`; the normal side `poll`, `common_use`.

| Variable | Uses | With `handler.c` | Without a handler |
|---|---|---|---|
| `hits` | `count_hit`, `poll` | true | null |
| `common` | `common_use`, on both sides | true | null |
| `isr_only` | `count_hit` | false | null |
| `main_only` | `poll` | false | null |
| `cell` | `count_hit` and an initializer, which is on no side | false | null |
| `scale` | both sides; `const` | false | false |
| `flag` | both sides; a copy in each unit, so no use of one object by both is known | null | null |

What is false becomes null, and what is true stays, with `callback.c` (a handler calls through a pointer),
`attribute.c` for AArch64 (Clang ignores the attribute, so the function may be a handler), `lost.c` (its
header is missing) and an entry for `gone.c` (there is no such file).

## `isr_limits`: why sharing may not be told

One item per reason and thing and profile: none for `isr.c` with `handler.c`; `no_interrupt_handler` for a
profile with `isr.c` alone, and beside it `undecided_handler` with `attribute.c` and
`incomplete_translation_unit` with `gone.c` (no `handler.c`: the handler may be the one undecided or unread); `indirect_call` of `DMA_IRQHandler` with `callback.c`; `ambiguous_call` of
`TIM_IRQHandler` with `amb_handler.c`, whose callee `amb_one.c` and `amb_two.c` both define (`background`
calls through a pointer on the normal side, which is not listed); `undecided_handler` for `attribute.c`;
`undecided_handler` and `incomplete_translation_unit` for `lost.c`; `incomplete_translation_unit` for `gone.c`.

## `--base`: `change.c` with and without `-DOLD`

`gone` is removed, `fresh` is new, `same` stays `unreferenced`, `state` goes from `never_read` to `single_file`.

## `macro` (ADR-095): `macro.c`

`made` is a plain name without an option, made by `ZETA` with `-DFIRST` and by `ALPHA` with `-DSECOND`: the
row has the first in the order of the profiles, not of the names. No macro makes `plain`.
