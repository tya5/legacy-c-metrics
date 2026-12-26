int chain(int x)
{
#if A
  if (x > 0) {
    return 1;
  }
#endif
#if A && B
  else
#endif
#if B
  {
    return 2;
  }
#endif
  return 0;
}
