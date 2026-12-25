__attribute__((weak)) int weak_fn(int a) { return a; }
__declspec(dllexport) void exported(void) { }
static inline int helper(int a, int b) { return a && b; }
__inline int plain_inline(void) { return 0; }
