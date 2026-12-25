#define SCALE(v) (v)
#define STEP(v) v++
#include "s.h"

int g(int y) {
  CHECK(y)
  return TWICE(y);
}
