int demo(int a, int b) {
#if FLAG
  if (a) {
#else
  if (b) {
#endif
    return 1;
  }
  return 0;
}
