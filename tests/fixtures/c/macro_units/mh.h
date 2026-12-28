#ifndef MH_H
#define MH_H

#ifndef EXTRA
#define EXTRA 1
#endif

#define TWICE(x) ((x) + (x))
#define ONCE(x) ((x) + 1)
#define NEVER 9

static inline int hv(int x) { return ONCE(x) + TWICE(EXTRA); }

#endif
