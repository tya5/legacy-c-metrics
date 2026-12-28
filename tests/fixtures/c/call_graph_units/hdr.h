#ifndef HDR_H
#define HDR_H

int leaf(int x);
int other(int x);

static inline int viaheader(int x) { return leaf(x) + leaf(x); }

static inline int pick(int x) {
#ifdef VARIANT_A
  return leaf(x);
#else
  return other(x);
#endif
}

#endif
