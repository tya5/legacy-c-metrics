#if TARGET_A
int pick(int x) { if (x) return 1; return 0; }
#else
int pick(int x) { return x; }
#endif
