int before(void) { return 0; }
static void *
#if FIRST
first_name(int a)
#else
second_name(long a, int b)
#endif
{
  return 0;
}
#if STATIC
static
#endif
int kept_name(void)
{
  return 1;
}
int list_fork(
#if WIDE
  int a, int b
#else
  int a
#endif
)
{
  return 2;
}
#if SHORT
int whole(int a)
#else
int whole(int a, int b)
#endif
{
  return 3;
}
MEMPOOL_DECLARE(pool, 4)
int after_macro(void)
{
  return 4;
}
int after(void) { return 5; }
