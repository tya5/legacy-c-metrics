#include "flag.h"

void count_hit(void);

void UART_IRQHandler(void) {
  flag = 1;
  count_hit();
}
