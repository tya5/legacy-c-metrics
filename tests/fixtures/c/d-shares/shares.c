#define CHECK(p) if (!(p)) return 0

int plain(int x)
{
  if (x)
    return 1;
  return 0;
}

int checked(int x)
{
  CHECK(x);
  return 0;
}

int armed(int x)
{
#if A
  if (x > 5)
    return 1;
#endif
  CHECK(x);
  return 0;
}

#if A
int guarded(int x)
{
  if (x)
    return 1;
  return 0;
}
#endif

int both(int x)
{
#if A
  CHECK(x);
#endif
  return x;
}
