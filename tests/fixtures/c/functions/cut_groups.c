int output(int p)
{
#if OPT
  return p + 1;
}

int output_opt(int p, int q)
{
#endif
  int used = p;
  if (p) {
    used = 0;
  }
#if OPT
  return used + 1;
#else
  if (used) { used = 2; }
  return used;
#endif
}

int unmatched(int x)
{
#if A
  if (x) {
#endif
  return x;
#if A
  }
#endif
}
