#ifdef FAST
static int pick(int x) { return x * 2; }
#else
static int pick(int x) { return x + 2; }
#endif
int use_pick(int x) { return pick(x); }
