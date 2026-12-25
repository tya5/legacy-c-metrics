#define MODE 1
#define ID(x) (x)
#include "guard.h"

#if defined(FEATURE) || LEVEL > 2
int leveled(void) { return 1; }
#if INNER
int inner;
#else
int outer;
#endif
#elif __has_include("guard.h") && HASX
int has_x;
#else
int neither;
#endif

int f(int x) {
#ifdef TRACE
  x++;
#endif
#if MODE > 0 || DEBUG_LEVEL || ID(ARG)
  x--;
#endif
  return x;
}
