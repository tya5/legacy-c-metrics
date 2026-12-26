int structure_arm(int x)
{
#if A
  if (x) {
    x++;
  }
#endif
  return x;
}

int operator_arm(int a, int b)
{
  if (a
#if A
      && b
#endif
  ) {
    return 1;
  }
  return 0;
}

int disagree(int a, int b, int c)
{
  return a
#if A
         && b
#endif
         && c;
}

int both_arms(int a, int b, int c)
{
  return a
#if A
         && b
#else
         && c
#endif
      ;
}
