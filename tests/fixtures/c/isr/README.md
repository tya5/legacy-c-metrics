# ADR-068: interrupt handlers and their evidence

Every value below is derived by hand from ADR-068, not taken from a run.

A function is an interrupt handler (ISR) in a profile when Clang accepted an interrupt
handler attribute for the profile's target (`attribute`, detail: the attribute's name and
arguments) or its Clang name matches a pattern of `[embedded] isr_names` (`name`, detail: the
pattern). Every reason found is evidence, sorted by profile, kind (`attribute`, `name`) and
detail. When Clang warned (`-Wunknown-attributes`, `-Wignored-attributes`) about an attribute
in a declaration of the function (a definition's up to its body), whether it is one is unknown:
`unknown/unsupported_language_extension`, even when its name matches. The judgement does not
depend on E (ADR-068 supplement). `ISR_COMPLEXITY` is the reading of the function's
`E_COMPLEXITY` for a handler (its value, or E's unavailability and reason), `not_applicable`
otherwise; `ISR_COUNT` counts the file's handlers and is unknown when the judgement of one of
its functions is.

## `a.c` and `b.c`

Profile `arm` compiles both with `--target=arm-none-eabi`, `riscv` with
`--target=riscv32-unknown-elf`; `isr_names = ["*_IRQHandler", "*_Handler"]`.

| Function | E_COMPLEXITY | `arm` | `riscv` |
|---|---|---|---|
| `irq` | 2 (`if`) | 2: `attribute interrupt("IRQ")` (written by the macro `IRQ` on the declaration, inherited by the definition) | `unsupported_language_extension`: RISC-V does not support the argument `IRQ` (`-Wignored-attributes` at 4:16, in the declaration) |
| `generic` | 1 | 1: `attribute interrupt` (ARM without a type) | 1: `attribute interrupt("machine")` (RISC-V's default) |
| `TIM2_IRQHandler` | 1 | 1: `name *_IRQHandler` (`*_Handler` needs `_Handler` at the end) | 1: the same |
| `SysTick_Handler` | 2 (`while`) | 2: `name *_Handler` | 2: the same |
| `USART1_IRQHandler` | 1 | 1: `attribute interrupt("FIQ")`, `name *_IRQHandler` | `unsupported_language_extension` (`FIQ` is not supported) although the name matches |
| `helper` | 1 | `not_applicable` | `not_applicable` |
| `odd` (`b.c`) | 1 | `unsupported_language_extension`: unknown attribute `bogus` | the same |
| `plain` (`b.c`) | 1 | `not_applicable` | `not_applicable` |
| `hidden` (`b.c`) | 1 | `unsupported_language_extension`: the `#pragma` that ignores `-Wunknown-attributes` does not hide it from the analysis | the same |

`ISR_COUNT`: `a.c` 5 in `arm` (`irq`, `generic`, `TIM2_IRQHandler`, `SysTick_Handler`,
`USART1_IRQHandler`), `unsupported_language_extension` in `riscv` (`irq`); `b.c`
`unsupported_language_extension` in both.

Without `isr_names` there are no name patterns: in `arm` `TIM2_IRQHandler` and
`SysTick_Handler` are `not_applicable`, `USART1_IRQHandler` has only its attribute, and
`a.c` counts 3.

## `c.c`

Profile `arm` compiles it with `--target=arm-none-eabi`, with the same `isr_names`.

| Function | E_COMPLEXITY | `arm` |
|---|---|---|
| `TIM3_IRQHandler` | `unresolved_effective_structure` (a cast to a variably modified type, ADR-004) | `unresolved_effective_structure`: `name *_IRQHandler`, a handler whatever its E |
| `local` | 1 | `not_applicable`: the unknown attribute `bogus` (`-Wunknown-attributes` at 5:24) is on a local declaration in the body, not on the function |

`ISR_COUNT`: 1 (`TIM3_IRQHandler`).

The warnings (`ignored_attribute`, ADR-092) name each attribute that made a judgement unknown,
where the unit writes it (for a macro, where it is used): in `b.c` `bogus` at 2:16 and 7:34 in
both profiles; in `a.c`, in `riscv` only, `interrupt` at 4:16 (the use of `IRQ`) and 20:16.

## `d.c` (ADR-092)

Profile `arm` compiles it with `--target=arm-none-eabi`, with the same `isr_names`. `optimize`
is in GCC's "Common Function Attributes" and Clang does not know it.

| Function | `arm` |
|---|---|
| `TIM4_IRQHandler` | 1: `name *_IRQHandler`, as without the attribute |
| `fast` | `not_applicable`: `__optimize__` is the same name |
| `mixed` | `unsupported_language_extension`: `bogus` is on no list |

One warning: `bogus` at 8:32. `ISR_COUNT`: `unsupported_language_extension` (`mixed`).

## `headers/` (ADR-024)

`shared.h` and `ticks.h` are read by `tu_a.c` (`-DFAST`) and `tu_b.c`, all with
`--target=arm-none-eabi`. Profile `p` builds both, `q` only `tu_a.c`.

- `vector`: `interrupt(KIND)` is `interrupt("FIQ")` in `tu_a.c` and `interrupt("IRQ")` in
  `tu_b.c`, so in `p` the judgement differs and `ISR_COMPLEXITY` is
  `unknown/translation_unit_dependent` with no evidence; in `q` it is 1 with
  `attribute interrupt("FIQ")`.
- `same`: 1 with `attribute interrupt("IRQ")` in `p` and `q`.
- `ISR_COUNT` of `shared.h`: `translation_unit_dependent` in `p` (`vector`'s judgement; the
  E of both functions agrees, so its `FUNCTION_COUNT` is 2), 2 in `q`.
- `tick` (`ticks.h`): `interrupt("IRQ")` in both units, but its body has an `if` only with
  `FAST`, so its E differs: in `p` `ISR_COMPLEXITY` is `translation_unit_dependent` with the
  evidence `attribute interrupt("IRQ")`; in `q` it is 2 with the same evidence.
- `ISR_COUNT` of `ticks.h`: 1 in `p` (the judgement agrees although the E, and so its
  `FUNCTION_COUNT`, does not) and 1 in `q`.
