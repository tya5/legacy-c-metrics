#define BASE (1 + 3)
#include "m.h"

int g(int y) {
  CHECK(y)
  CHECK(y + 1)
  return ONE;
}
