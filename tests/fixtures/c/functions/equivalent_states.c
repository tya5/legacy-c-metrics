int demo(int a, int b) {
#if A
  if (a) {
#else
  if (b) {
#endif
#if B
  if (a) {
#else
  if (b) {
#endif
#if C
  if (a) {
#else
  if (b) {
#endif
#if D
  if (a) {
#else
  if (b) {
#endif
#if E
  if (a) {
#else
  if (b) {
#endif
#if F
  if (a) {
#else
  if (b) {
#endif
#if G
  if (a) {
#else
  if (b) {
#endif
    return 1;
  }
  }
  }
  }
  }
  }
  }
  return 0;
}
