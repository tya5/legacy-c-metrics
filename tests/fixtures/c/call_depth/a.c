#include "util.h"

int leaf(void) { return 0; }
int one(void) { return ext_put(1); }
int two(void) { return one() + leaf(); }
int three(void) { return two(); }
int via_header(int c) { return wrap(c) + three(); }
int lonely(void) { return 0; }

int self_rec(int n) { return n ? self_rec(n - 1) : 0; }
int ping(int n);
int pong(int n) { return n ? ping(n - 1) : 0; }
int ping(int n) { return n ? pong(n - 1) : 0; }
int to_cycle(void) { return ping(3); }

int apply(int (*f)(int)) { return f(1); }
int to_apply(void) { return apply(wrap); }
int fp_only(int (*f)(void)) { return f(); }
int both(void) { return to_cycle() + to_apply(); }

int twin(void) { return 0; }

void TIM2_IRQHandler(void) { three(); }
void USART1_IRQHandler(void) { to_cycle(); }
void DMA1_IRQHandler(void) { lonely(); }
