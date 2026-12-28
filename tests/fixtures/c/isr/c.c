/* ADR-068 supplement: the judgement depends neither on E nor on the body. */
void TIM3_IRQHandler(void) { (void)__builtin_choose_expr(1, 0, 1); }

void local(void) {
  int x __attribute__((bogus)) = 0;
  (void)x;
}
