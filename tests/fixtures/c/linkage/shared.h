#ifndef SHARED_H
#define SHARED_H
static inline int shared_inline(int x) { return x + 1; }
int shared_var;
int shared_fn(void) { return 0; }
#endif
