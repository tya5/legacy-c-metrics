#ifndef NAME
#define NAME self_a
#include "self.c"
#undef NAME
#define NAME self_b
#endif
int NAME(int a) { return a ? 1 : 0; }
