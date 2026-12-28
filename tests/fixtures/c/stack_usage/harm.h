#if MODE
static inline int get(void) { return 1; }
#else
static inline int get(void) { return 2; }
#endif
