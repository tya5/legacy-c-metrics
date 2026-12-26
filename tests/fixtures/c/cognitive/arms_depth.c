int depth_varies(int a, int b)
{
#if A
  if (a) {
#endif
    if (b) {
      return 1;
    }
#if A
  }
#endif
  return 0;
}
