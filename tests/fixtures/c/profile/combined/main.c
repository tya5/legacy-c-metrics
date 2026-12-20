#if __has_include(__DATE__)
#include __DATE__
int selected(int x) { STEP(x); return 0; }
#else
int selected(int x) { while (x) --x; return x; }
#endif
