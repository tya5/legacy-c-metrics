// ADR-069 fixture header: read by x1.c, y.c and x2.c. See README.md.
char *gets(char *);
#ifdef ONE
#define TWO(b) gets(b)
#else
#define TWO(b) (gets(b), gets(b))
#endif
static inline void both(char *b) {
  TWO(b);
}
