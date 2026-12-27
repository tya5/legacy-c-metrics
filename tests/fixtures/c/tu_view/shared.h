#ifndef SHARED_H
#define SHARED_H

static int varies(int x) {
#if WIDE
  if (x > 10)
    return 2;
#endif
  if (x > 0)
    return 1;
  return 0;
}

static int same(int x) {
  if (x)
    return 1;
  return 0;
}

#endif
