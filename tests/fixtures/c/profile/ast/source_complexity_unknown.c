typedef int T;
int f(int x) { T y = x && 1; return y; }
void g(int x) {
#if ENABLE
  if (x) {}
#else
  while (x) { break; }
#endif
}
