static void *
#if FIRST
first_name(int a)
#else
second_name(long a, int b)
#endif
{
  if (a > 1) { a++; }
  if (a > 2) { a++; }
  if (a > 3) { a++; }
  return 0;
}

int plain(int a)
{
  if (a > 1) { a++; }
  if (a > 2) { a++; }
  if (a > 3) { a++; }
  return a;
}
