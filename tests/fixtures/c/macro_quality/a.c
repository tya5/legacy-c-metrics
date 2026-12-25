/* ADR-032 fixture; the hand derivation is in README.md. */
#include "guard.h"
#include "guard.h"

int f(void);
int puts(const char *);
int counter;

#define SQ(x) ((x) * (x))
#define SHOW(x) (puts(#x), (x))
#define CAT(a, b) (a##b + a##b)
#define BOTH(...) ((__VA_ARGS__) + (__VA_ARGS__))
#define MAX(a, b) ((a) > (b) ? (a) : (b))
#define NEXT() (++counter)
#if 0
#define OPEN(x
#endif

int use(int i, int a) {
  int r = SQ(i++);
  r += SQ(f());
  r += SQ(NEXT());
  r += SQ(a);
  r += SQ(sizeof(a));
  r += MAX(a, i += 2);
  r += SHOW(i++);
  r += BOTH(i--, 1);
  r += CAT(1, 2);
  return r;
}

#define MODE 2
#define LIMIT 10
enum { l1 = LIMIT };
#define LIMIT 10
enum { l2 = LIMIT };
#define LIMIT 20
enum { l3 = LIMIT };
#undef LIMIT
#define LIMIT 30
enum { l4 = LIMIT + MODE };

#define LEVEL 1
enum { lv = LEVEL };
#include "conf.h"

#define FEATURE
#ifdef FEATURE
enum { feature = 1 };
#endif
#define OTHER 0
#if defined(OTHER)
enum { other = 1 };
#endif
#ifndef BUFSIZE_DEFAULT
#define BUFSIZE_DEFAULT 64
#endif
