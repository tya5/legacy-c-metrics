#define LEVEL 2
#include "limits.h"
#include <outside.h>

#ifdef INNER
#endif
#ifndef OUTER
#endif
#if defined(LOG) && WIDTH > 16
int wide;
#endif
#undef UNUSED_MACRO

int report(const char *fmt, ...);

#define LOCAL(a) ((a) && OUTSIDE_FLAG && CMD)

int f(int a) {
  return OUTER(a) + OUTER(a) + LOG("%d", WIDTH) + NAMED("x") + LOCAL(a);
}

#ifdef BROKEN
#error broken profile
#endif
