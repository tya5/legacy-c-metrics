int (*fp(void))(int) { return 0; }
int amb(void) {
#if X
  return 0; }
#else
  return 1; }
#endif
int kept(int a) { return a; }
