int opaque(int a, int b, int *p) {
  size_t n = a && b ? 1 : 2;
  unsigned long m = (unsigned long)a || n;
  __asm volatile ("add %0" : "=r" (a) : "r" (b) : "memory");
  void *target = &&done;
  if (n) {
    m = sizeof(struct s) && b;
  }
done:
  return (int)(m + (n ? 1 : 0));
}
