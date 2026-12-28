#ifndef UTIL_H
#define UTIL_H
int ext_put(int c);
static inline int wrap(int c) { return ext_put(c); }
#endif
