#define OPEN ( \
  {
#define CLOSE }
/* leading comment */ #if 0
int same(void) { return 0; }
#elif TARGET
int same(void) { return 1; }
#else
int same(void) { return 2; }
#endif
int common(void) {
#if TARGET
  if (check()) { return 1; }
#else
  return 0;
#endif
}
#if OUTER
#if INNER
int nested(void) { return 3; }
#else
int nested(void) { return 4; }
#endif
#endif
