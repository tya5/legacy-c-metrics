#define BODY(x) if (x) return 1
int alternative(void);
#if ENABLE
int alternative(void) { return 1; }
#else
int alternative(void) { return 0; }
#endif

int shared(int x) {
#if ENABLE
  BODY(x);
#else
  while (x) { break; }
#endif
  return 0;
}

typedef int T;
int undecided_s(int x) { T y = x; return y; }
