int pick(int a) {
#if CASE_A
  if (a == 1) {
#elif CASE_B
  if (a == 2) {
#elif CASE_C
  if (a == 3) {
#endif
    return 1;
  }
  return 0;
}
int after(void) { return 1; }
