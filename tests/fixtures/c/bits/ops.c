/* ADR-064 fixture: BITWISE_EXPRESSION_COUNT. Hand derivation: README.md.
   Profile p compiles the file as it is, profile q with -DQ. */
#define MASK(x) ((x) & 0xff)
#define SET(x, b) ((x) |= (b))

int ops(int a, int b) {
  int r = a & b;
  r |= a | b;
  r ^= a ^ b;
  r <<= 1;
  r = r << 2 >> 1;
  r >>= 1;
  r = ~r;
  return r;
}

int logical(int a, int b) { return (a && b) || !a; }

int address(int *p) {
  int x = 0;
  int *y = &x;
  int *q = &p[0];
  return *q + *y + -x + (x ? 1 : 2);
}

int mixed(int a, int b) {
  if (a && b & 1)
    return a & b;
  return 0;
}

int in_sizeof(int a) { return (int)sizeof(a & 1) + (int)sizeof(~a); }

int in_macro(int a) {
  SET(a, 1);
  return MASK(a) ^ 3;
}

int assign(int a) {
  a &= 1;
  a |= 2;
  a ^= 4;
  a <<= 1;
  a >>= 1;
  return a;
}

int shifts(int a) { return (a << 1) + (a >> 2); }

int tilde(int a) { return ~a; }

int arm(int a) {
#ifdef Q
  return a & 1;
#else
  return a | 1 | 2;
#endif
}
