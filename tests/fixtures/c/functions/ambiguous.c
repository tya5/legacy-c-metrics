int different_end(void) {
#if TARGET
  return 0; }
#else
  return 1; }
#endif
int independent(void) { return 0; }
#if TARGET
int different_start(void) {
#else
int different_start(int x) {
#endif
  return 0;
}
int second(void) { return 0; }
int split(
#if TARGET
  int x
#else
  long x
#endif
) { return 0; }
int third() { return 0; }
int implicit_alternative(void) {
#if TARGET
  if (check()) {
#endif
  return 0;
}
