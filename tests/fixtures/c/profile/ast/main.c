#include "ops.h"
void demo(int x) {
  if (x) {}
#if ENABLE
  BODY(x)
  PASS(if (x) {})
#else
  while (x) { break; }
#endif
}
