# ADR-065: volatile and register (MMIO) accesses

Every value below is derived by hand from ADR-065, not taken from a run.

An access is a read (an lvalue-to-rvalue conversion), a write (the left operand of `=`) or a
read_write (the left operand of a compound assignment, the operand of `++`/`--`). Its target
is the expression accessed. `VOLATILE_ACCESS_COUNT` counts the accesses whose target type is
volatile-qualified; `REGISTER_ACCESS_COUNT` those whose target is at a fixed address: from
the target through `.`/`->` (left operand), a subscript (pointer or array side), unary `*`
(operand) and a `+`/`-` of pointer type (pointer side, whatever the other operand), parentheses
and casts removed, an integer constant expression is reached.

An enumeration entry is `line:column kind flags macro ×count`: the position is the
expansion location where the target starts (an access from an `#include` in the body is at
that directive's `#`); the macro is the name of the outermost expansion the target comes
from. Entries with the same position, kind, flags and macro are one entry with a count.
Entries are sorted by position, kind (`read`, `write`, `read_write`), `volatile`, `register`
and macro.

## `m.c` (profile `p`: `clang -c m.c`)

`GPIOA` is `((GPIO_TypeDef *)GPIOA_BASE)` with `GPIOA_BASE` `(PERIPH_BASE + 0x20000u)`, an
integer constant expression. `MODER` and `ODR` are `volatile uint32_t`, `PLAIN` is not.

| Function | Accesses | VOLATILE | REGISTER |
|---|---|---|---|
| `cmsis` | `28:3 write volatile register GPIOA ×1`, `29:3 write register GPIOA ×1` (`PLAIN` is not volatile), `30:10 read volatile register GPIOA ×1` | 2 | 3 |
| `fixed` | `34:3 write volatile register ×1`, `35:3 write volatile register ×1` (address 0 is no exception), `36:3 read_write volatile register RCC_CR ×1` | 3 | 3 |
| `table` | `40:3 write volatile register ×1` (a subscript of a cast constant), `41:10 read register ×1` (the element type is not volatile); the read of `i` is neither | 1 | 2 |
| `through_pointer` | `46:3 write volatile ×1`, `47:3 read_write volatile ×1`: through the pointer variable `reg`, so no register (the value flow is not followed); the reads of `reg` itself are of a non-volatile pointer | 2 | 0 |
| `poll` | `51:3 read_write volatile ×1` (a member of the volatile struct `flags`), `52:3 write volatile ×1`, `52:11 read volatile ×1`, `54:10 read volatile ×1`; `plain` is neither | 4 | 0 |
| `counters` | `58:3 read_write volatile ×1` (`+=`), `59:5 read_write volatile ×1` (`++ticks`: the target starts at `ticks`), `60:3 read_write volatile ×1` | 3 | 0 |
| `macros` | `64:3 write volatile register LED_ON ×1` (`GPIOA` is inside `LED_ON`; the outermost is named), `65:3 read volatile TOGGLE ×1`, `65:3 write volatile TOGGLE ×1`, `66:3 read_write volatile TWICE ×2` (one expansion makes two accesses at one position) | 5 | 1 |
| `included` | `70:1 write volatile ×1`, `70:1 write volatile register RCC_CR ×1`: both accesses of `body.inc` are at the `#` of the `#include` in the body | 2 | 1 |
| `in_sizeof` | none: the operands of `sizeof` are not evaluated | 0 | 0 |
| `none` | none (`plain` and `a` are neither volatile nor at a fixed address) | 0 | 0 |
| `arithmetic` | `83:3 write volatile register ×1` (`+ 1` on a cast constant is the address of `[1]`), `84:3 write volatile register ×1` (the pointer is the right operand), `85:3 write volatile register ×1` (`- i`: the other operand need not be constant), `86:3 write volatile ×1` (`p + 1` through the pointer variable `p`: no register); the reads of `p` and `i` are neither | 4 | 3 |

`lcm report --group-by file` sums the function values (unique-source additive): `m.c`
`VOLATILE_ACCESS_COUNT` 26, `REGISTER_ACCESS_COUNT` 13.

## `headers/` (ADR-024)

`shared.h` is read by `tu_a.c` (`-DLATE`) and `tu_b.c`. Profile `p` builds both, `q` only
`tu_a.c`. `ready` is `extern volatile unsigned int`.

- `kick`: `tu_a.c` gives `6:3 write volatile ×1`, `8:3 write volatile ×1`; `tu_b.c` gives
  `8:3 write volatile ×1`, `10:3 write volatile ×1`. Both values are 2 and 0, but the
  enumerations differ, so in `p` both values are `unknown/translation_unit_dependent` and
  the function has no `p` entries. In `q`: 2 and 0, entries `6:3` and `8:3`.
- `same`: `14:48 read volatile ×1` in every unit: 1 and 0 in `p` and `q`, one entry for each
  profile.
- `a_only` (`tu_a.c`): 0 and 0 (the call `kick()` is no access). `b_only` (`tu_b.c`): 0 and
  0 in `p`, `missing_build_profile` in `q`.
