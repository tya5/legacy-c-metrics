int opt(int a);
int out(int a)
{
#if ENABLE
  return opt(a);
}
int out_opt(int a, int b)
{
#endif
  return a;
}
int kept(void) { return 1; }
