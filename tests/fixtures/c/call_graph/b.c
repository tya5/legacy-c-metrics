#include "util.h"

int leaf(int x);
int made(int x);

int dup(int x) { return x + 1; }

int other(int x) { return twice(x) + leaf(x) + dup(x) + made(x); }

int spare(int x) { return x * 2; }
