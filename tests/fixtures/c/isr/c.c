/* ADR-068 supplement: the judgement depends neither on E nor on the body. */
void TIM3_IRQHandler(void) { int n = 1; (void)(int (*)[n])0; }

void local(void) {
  int x __attribute__((bogus)) = 0;
  (void)x;
}
