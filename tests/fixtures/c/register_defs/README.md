# ADR-071: register accesses by registered type and variable names

Every value below is derived by hand from ADR-071 (and its supplement) and ADR-065, not
taken from a run.

An access (ADR-065) is a register access when its walk from the target (through `.` and
`->` to the left operand, a subscript to its pointer or array operand, unary `*` to its
operand and a pointer-typed `+` or `-` to its pointer operand, parentheses and casts
removed) reaches an integer constant expression (`address`); else when an expression on the
way is of a type with a name a `register_types` pattern matches (`type`: the typedef names
of its sugar and its struct or union tag; for the left operand of `->`, the type it points
to); else when the walk ends at a variable whose name a `register_variables` pattern matches
(`variable`). Within a rule, the first matching pattern in name order is recorded. An access
to a pointer's own value (the walk takes no step and the target is a pointer) is neither
`type` nor `variable`.

The profile `p` compiles with the host target;
`register_types = ["*_TypeDef", "GPIO_*", "TIM_*", "spi_regs"]` (in name order, `*` sorts
first) and `register_variables = ["PORT*", "UART_*", "gpio"]`. Every access below is a
write counted once.

## `m.c`

| Function | Access | With the registrations | Without |
|---|---|---|---|
| `gpio_on` | `gpio->ODR` (24:3) | volatile, `type *_TypeDef`: `gpio` points to `GPIO_TypeDef`, which `*_TypeDef` and `GPIO_*` match (the first in name order wins); the walk also ends at the variable `gpio` (`gpio` matches), but `type` comes before `variable` | volatile |
| `timer_reset` | `t->CNT` (27:30) | volatile, `type TIM_*`: `t` points to `Timer`, a typedef of the typedef `TIM_Block` | volatile |
| `spi_send` | `spi->DR` (29:51) | not volatile, `type spi_regs` (the tag of `struct spi_regs`) | none |
| `port_set` | `PORTA` (31:23) | volatile, `variable PORT*`: no step, the target is the variable | volatile |
| `uart_put` | `*UART_DR` (33:29) | volatile, `variable UART_*`: one step (`*`) to the variable | volatile |
| `direct` | `GPIOA->MODER` (35:21) | volatile, `address` (the base is the constant cast by the macro `GPIOA`; `*_TypeDef` matches too, but `address` comes first) | the same |
| `plain` | `*p` (37:36) | volatile only: `p` matches no pattern | volatile |

The reads of the pointers `gpio`, `t`, `spi`, `UART_DR` and `p` themselves are not volatile
and take no step: no registration applies (the read of `UART_DR` would otherwise be
`variable UART_*`, that of `gpio` `variable gpio`), so none is enumerated.

VOLATILE_ACCESS_COUNT is 1 for every function but `spi_send` (0). REGISTER_ACCESS_COUNT is
1 for every function but `plain` with the registrations; without them only `direct` has 1.

## `headers/`

`regs.h` is read by `tu_a.c` and `tu_b.c` in `p`. `set`'s `g->ODR` (8:43) is volatile,
`type *_TypeDef` in both units, so the agreed enumeration keeps the rule and the pattern
(ADR-024).
