int unread(int x)
{
#if A
  if unlikely(x) {
    return 1;
  }
#else
  if (x) {
    return 2;
  }
#endif
  return 0;
}
