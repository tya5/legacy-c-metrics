#define DECL2(t, a, b) t a = 0, b = 1
#define BLOCK(v) { int v##_t = 0; (void)v##_t; }

int plain(int a, int b)
{
  int x = a;
  int y, z;
  char *p = 0, q[4];
  return x + y + z + (p != 0) + q[0] + b;
}

int statics(void)
{
  static int calls;
  extern int ext;
  int helper(int);
  typedef int T;
  T t = 0;
  struct S { int f; } s;
  enum { K1, K2 } e;
  register int r = 1;
  calls++;
  return ext + helper(t) + s.f + e + r;
}

int loops(int n)
{
  int sum = 0;
  for (int i = 0; i < n; i++) {
    int sq = i * i;
    sum += sq;
  }
  for (int a = 0, b = 1; a < n; a++)
    sum += b;
  while (n--) {
    int w = n;
    sum += w;
  }
  return sum;
}

int stmtexpr(int a)
{
  int v = ({ int t = a; t + 1; });
  return ({ int u = v; static int s2; u + s2; });
}

int vla(int n)
{
  int a[n];
  int (*pf)(void) = 0;
  return sizeof a + (pf != 0);
}

int hidden(int x)
{
  DECL2(int, m, k);
  BLOCK(m)
  int plainv = x;
  return m + k + plainv + x;
}

int arm(int x)
{
#if A
  int a1 = x, a2 = 1;
#else
  int b1 = x;
#endif
  int common = 0;
  return common + x;
}

int declonly(void)
{
  int f(int);
  extern int g;
  typedef long L;
  struct T2 { int a; };
  enum E2 { X2 };
  return f(1) + g + X2;
}
