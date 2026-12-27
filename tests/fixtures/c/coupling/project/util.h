#ifndef UTIL_H
#define UTIL_H
#include "config.h"
#define LIMIT SCALE(3)
#if LEVEL > 1
static inline int clamp(int x) { return x > LIMIT ? LIMIT : x; }
#endif
#endif
