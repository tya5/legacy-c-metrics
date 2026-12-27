#include "util.h"

#define TWICE(v) twice(v)
#define MAKE(name)                                                             \
  int name(int x) { return leaf(x); }

int leaf(int x);
int ext(int x);

static int helper(int x) { return x + 1; }

int dup(int x) { return x - 1; }

int leaf(int x) { return x; }

MAKE(made)

int calls(int (*fp)(int), int x) {
  struct {
    int (*cb)(int);
  } s = {fp};
  int y = helper(x) + helper(x) + TWICE(x) + (*leaf)(x);
  y += fp(x) + (*fp)(x) + s.cb(x);
  y += dup(y) + ext(y);
  if (__builtin_expect(y > 0, 1))
    y += ({ leaf(y); });
  return y;
}

int chosen(int x) { return __builtin_choose_expr(1, leaf(x), helper(x)); }

int spare(int x) { return x; }
