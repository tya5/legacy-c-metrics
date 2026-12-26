#define CHECK(c) if (!(c)) return -1
#define FAIL(l) goto l
#define SKIP_NEG(x) do { if ((x) < 0) break; } while (0)
#define PLAIN(x) ((x) + 1)

int arms(int x)
{
#if A
  return x;
#else
  return 0;
#endif
}

int jumps(int x)
{
  while (x) {
    if (x == 1)
      break;
    if (x == 2)
      continue;
    x--;
  }
  if (x)
    goto out;
  x = 7;
out:
  return x;
}

int hidden(int x)
{
  CHECK(x);
  FAIL(done);
  x = 1;
done:
  return x;
}

int loops(int *v, int n)
{
  int i;
  for (i = 0; i < n; i++)
    SKIP_NEG(v[i]);
  return n;
}

int computed(int n)
{
  void *target = n ? &&one : &&two;
  goto *target;
one:
  return 1;
two:
  return 2;
}

int stmtexpr(int x)
{
  int y = ({ if (x) return 5; x + 1; });
  return y;
}

int arm_macro(int x)
{
#if A
  CHECK(x);
#endif
  return x;
}

int incr(int x)
{
  return PLAIN(x);
}
