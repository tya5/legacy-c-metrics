#define SCALE(v) TWICE(v)
#define STEP(v) v++; v++
#include "s.h"

int kinds(int n) {
  int total = 0, i;
  for (i = 0; i < n; i++)
    total += i;
  do {
    n--;
  } while (n > 0);
  switch (n) {
  case 0:
    total++;
    break;
  default:
    ;
  }
  if (total > 3)
    goto done;
  else
    total = -total;
done:
  return total;
}

int loops(int n) {
  int sum = 0;
  for (int j = 0; j < n; j++) {
    if (j == 2)
      continue;
    sum += j;
  }
  while (sum > 100)
    sum /= 2;
  return sum;
}

int guarded(int x, int n, struct box *b, struct box s) {
  CHECK(x)
  CHECK(x > 1)
  int y = TWICE(x + 1);
  INC(y);
  return PICK(b, n - 1) + COUNT(s) + y;
}

int odd(int n, void *p) {
  CHECK(n)
  return ((int (*)[n])p)[0][0];
}
