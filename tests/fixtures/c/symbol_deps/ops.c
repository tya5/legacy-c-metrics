#include "util.h"

extern int counter;

int twice(int x) { return 2 * x; }

int helper(int x) { return x + counter; }

int local_max(int x) { return x < 0 ? 0 : x; }
