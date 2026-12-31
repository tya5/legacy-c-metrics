int typed(void) ATTR(x) { return 0; }
untyped(a) ATTR(x) { return a; }
API EXPORT(int) worded(void) { return 0; }
struct s EXPORT(x) tagged(void) { return 0; }
EXPORT(int) trailed(void) ATTR(x) { return 0; }
int listed(a) int a; { return a; }
EXPORT(int) old_list(a) int a; { return a; }
EXPORT(T) old_t(a) T a; { return a; }
untyped_old(a) ATTR(x) T a; { return a; }
POOL(p) EXPORT(int) pooled_old(a) int a; { return a; }
int listed_after(a) ATTR(x) int a; { return a; }
plain_old(a) int a; { return a; }
EXPORT(int) after(void) { return 0; }
API EXPORT(int) old_api(a) int a; { return a; }
