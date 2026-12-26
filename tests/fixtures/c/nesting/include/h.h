#ifdef WIDE
static inline int widened(void) { return 1; }
#endif
static inline int shared(int v) { return v; }
static inline int twisted(int v) { return PICK(v); }
