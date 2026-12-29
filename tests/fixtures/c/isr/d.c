/* ADR-092: GCC's common function attributes have nothing to do with interrupts. */
#define FAST __attribute__((optimize("O2")))

FAST void TIM4_IRQHandler(void) {}

__attribute__((__optimize__("O2"))) void fast(void) {}

__attribute__((optimize("O2"), bogus)) void mixed(void) {}
