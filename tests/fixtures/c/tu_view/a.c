#define WIDE 1
#include "shared.h"

int a(int v) {
  if (v > 1)
    return varies(v);
  return same(v);
}
