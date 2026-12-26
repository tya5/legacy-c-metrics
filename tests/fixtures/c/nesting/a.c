#define WIDE
#define PICK(v) ((v) ? 1 : 0)
#include "h.h"
#define EACH(i, n) for (i = 0; i < (n); i++)

int hidden(int n) {
  int i, t = 0;
  EACH(i, n) {
    if (i & 1)
      t++;
  }
  return t;
}

int chain(int a, int b) {
  if (a) {
    return 1;
  } else if (b) {
    while (b > 0)
      b--;
  } else {
    return 2;
  }
  return 0;
}

int inner(int a) {
  while (({
    int c = 0;
    if (a > 1)
      c = 1;
    c;
  }))
    a--;
  return a;
}

int flat(void) { return 0; }
