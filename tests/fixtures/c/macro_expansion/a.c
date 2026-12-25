#define BASE 4
#include "m.h"

#if LEVEL > 1 && ONE
int leveled = ONE;
#endif

EMPTY int a = ADD(ONE, 2);
const char *s = STR(hello world);
int CAT(var, 1) = 0;
int CAT(ONE, 2) = 0;
const char *t = STR(ONE);
int arr[] = {PAIR(ONE)};
int c = B;
int n = NEG(NEG(ONE));
int ap = APPLY(ID);

int f(int x) {
  CHECK(x)
  return 0;
}

#include "e.h"
int h(int x) {
  TEST(x)
  return WRAP(x);
}
