#include "config.h"
#include <vendor.h>

int b(int v) {
#if LEVEL > 1
  return v + EXTRA + VENDOR + __LINE__;
#else
  return v;
#endif
}
