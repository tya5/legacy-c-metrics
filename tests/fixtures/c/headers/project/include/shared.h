#ifndef SHARED_H
#define SHARED_H

#define GETTER(n) static inline int get_##n(void) { return n; }

static inline int same(int x) {
  if (x)
    return 1;
  return 0;
}

static inline int varies(int x) {
#if WIDE
  if (x > 1)
    return 2;
#endif
  if (x)
    return 1;
  return 0;
}

#ifdef ONLY_A
static inline int only_a(int x) {
  if (x)
    return 2;
  return 0;
}
#endif

#ifdef NEVER
static inline int never(void) { return 0; }
#endif

GETTER(1);

#endif
