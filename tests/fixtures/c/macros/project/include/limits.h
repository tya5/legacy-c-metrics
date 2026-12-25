#ifndef LIMITS_H
#define LIMITS_H

#if defined(WIDE)
#define WIDTH 32
#else
#define WIDTH 16
#endif

#define INNER(x) ((x) ? 1 : 0)
#define OUTER(x) INNER(x)
#define LOG(fmt, ...) report(fmt, __VA_ARGS__)
#define NAMED(args...) report(args)
#define UNUSED_MACRO 7
#if LEVEL > 1
#endif

#endif
