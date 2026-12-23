int p_void(void) { return 0; }
int p_empty() { return 0; }
int p_named(int a, char *b) { return a; }
int p_unnamed(int, char *) { return 0; }
int p_variadic(const char *fmt, ...) { return 0; }
int p_fnptr(int (*cb)(int, int), int n) { return n; }
int p_array(int a[2], int b[]) { return a[0]; }
