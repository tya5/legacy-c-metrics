#define X(a) \
  ((a) && 1)
/* lead */ #if 0
#ifdef A
int a;
#endif
#elif defined(B) && \
  (C || D)
int b;
#else
const char *s = "#if X && Y";
#endif
/* #if G */
#ifndef Z
#endif
