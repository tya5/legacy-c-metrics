#include "leaf.h"
#if 1
int kept(int x) {
  if (x) return 1;
  return 0;
}
#endif
int uncertain(void) {
  __extension__ (0);
  return 0;
}
