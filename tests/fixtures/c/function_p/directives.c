int mixed(int a, int b) {
#if defined(A) && defined(B)
    a += 1;
#ifdef C
    a += 2;
#elif defined(D) || defined(E)
    a += 3;
#else
    a += 4;
#endif
#elif X
    a += 5;
#else
    a += 6;
#endif
    return a + b;
}

int plain(int x) { return x; }

#if OUTER
int wrapped(void) {
#ifndef Q
  return 1;
#else
  return 2;
#endif
}
int inside(void) { return 1; }
#endif

#ifdef BEFORE
#endif
int edge(void) { return 0; }
#ifdef AFTER
#endif

int sequential(int a) {
#if A
  a++;
#endif
#if B || C
  a--;
#endif
  return a;
}
