extern int limit;

int helper(int x) {
  static int *base = &limit;
  return x - *base;
}
