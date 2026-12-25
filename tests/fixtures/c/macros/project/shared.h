#define D(x) ((x) ? 1 : 0)

static inline int pick(int a) {
  int base = D(a);
#ifdef TWO
  return base + D(a) + D(a);
#else
  return base + D(a);
#endif
}
