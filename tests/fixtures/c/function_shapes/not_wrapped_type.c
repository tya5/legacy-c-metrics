int typed(void) ATTR(x) { return 0; }
untyped(a) ATTR(x) { return a; }
API EXPORT(int) worded(void) { return 0; }
struct s EXPORT(x) tagged(void) { return 0; }
EXPORT(int) trailed(void) ATTR(x) { return 0; }
int listed(a) int a; { return a; }
EXPORT(int) old_list(a) int a; { return a; }
