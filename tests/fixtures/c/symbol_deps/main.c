#include "util.h"

extern int counter;
extern int limit;
extern int ext_flag;
extern int spare;
int twice(int x);
int helper(int x);

static int square(int x) { return x * x; }

int (*const table[])(int) = {twice, square};

int apply(int (*f)(int), int x) { return f(x); }

int local_max(int x) { return x > limit ? limit : x; }

int main(void) {
  counter = limit + ext_flag;
  int *p = &counter;
  int n = sizeof(spare);
  return apply(helper, *p) + apply(twice, n) + clamp(n);
}
