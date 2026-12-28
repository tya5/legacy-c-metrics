/* ADR-068: interrupt handlers by attribute and by name. */
#define IRQ __attribute__((interrupt("IRQ")))

void irq(void) IRQ;
void irq(void) {
  static int ticks;
  if (ticks)
    ticks = 0;
}

__attribute__((interrupt)) void generic(void) {}

void TIM2_IRQHandler(void) {}

void SysTick_Handler(int n) {
  while (n)
    n--;
}

__attribute__((interrupt("FIQ"))) void USART1_IRQHandler(void) {}

void helper(void) {}
