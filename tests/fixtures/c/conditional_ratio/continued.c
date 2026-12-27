#if defined(A) && \
    defined(B)
int x;
#define INSIDE(a) \
    ((a) + 1)
#endif
int y;
