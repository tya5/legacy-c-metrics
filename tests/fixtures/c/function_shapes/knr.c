int old_add(a, b)
int a;
int b;
{ return a + b; }
char *old_ptr(p)
char *p;
{
  if (p) return p;
  return 0;
}
int old_bare(a) { return a; }
int old_t(x) T x; { return x; }
