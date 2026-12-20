#include "branch.h"
#if MODE == 1
int choice(int x) {
  if (x == 1) return 1;
  WRAP(x);
  return 0;
}
#elif MODE == 2
int choice(int x) {
  if (x == 2) return 2;
  WRAP(x);
  return 0;
}
#else
int choice(int x) {
  if (x == 3) return 3;
  WRAP(x);
  return 0;
}
#endif
int independent(int x) {
#if AUX
  if (x == 4) return 4;
#endif
  WRAP(x);
  return 0;
}
