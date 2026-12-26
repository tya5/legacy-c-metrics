int dropped(int x, int y, int z)
{
#if A
  if (x) {
#endif
#if !A
  if (y) {
#endif
    if (z) {
      return 1;
    }
  }
  return 0;
}
