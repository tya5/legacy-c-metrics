#if FEATURE
#include "include/shared.h"

int feature(int x) {
  if (x)
    return same(x);
  return 0;
}
#endif
