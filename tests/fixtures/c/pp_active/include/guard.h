#ifndef GUARD_H
#define GUARD_H

#if MODE == 1
int mode_one(void);
#elif MODE == 2
int mode_two(void);
#else
static inline int other(void) { return 0; }
#endif

static inline int pick(void) {
#if MODE == 1
  return 1;
#else
  return 2;
#endif
}

#endif
