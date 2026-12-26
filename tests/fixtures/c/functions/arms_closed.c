int closed_by_arms(int x)
{
#if A
  if (x) {
    return 1;
  } else {
#endif
    x = 2;
#if A
  }
#endif
  return x;
}
