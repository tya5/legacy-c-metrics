int alternative(void);
#if ENABLE
int alternative(void) { return 1; }
#else
int alternative(void) { return 0; }
#endif

int undecided_s(int x) { return ({ x; }); }
