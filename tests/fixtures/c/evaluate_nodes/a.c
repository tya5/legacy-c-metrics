#define MAX(a, b) __extension__ ({ __typeof__ (a) _a = (a); __typeof__ (b) _b = (b); _a > _b ? _a : _b; })
int plain(int x, int y) { if (x) return y; return 0; }
int typeof_decl(int x) { __typeof__(x) y = x; if (y) return 1; return 0; }
int typeof_type(int x) { __typeof__(int) y = x; if (y) return 1; return 0; }
int typeof_cast(int x) { if ((__typeof__(x))x) return 1; return 0; }
int max_macro(int x, int y) { if (MAX(x, y)) return 1; return 0; }
int auto_type(int x) { __auto_type y = x; if (y) return 1; return 0; }
int atomic_load(int *p) { if (__atomic_load_n(p, __ATOMIC_RELAXED)) return 1; return 0; }
int func_name(void) { return __func__[0] ? __builtin_LINE() : 0; }
int compatible(int n) { return __builtin_types_compatible_p(int[n ? 2 : 3], int) ? 1 : 0; }
int chosen(int n) { return __builtin_choose_expr(1, n ? 2 : 3, n && 1 || n); }
int atomic_type(int n) { _Atomic(int) a = n ? 1 : 0; return a; }
int complex_type(int n) { _Complex double z = n ? 1.0 : 2.0; return z != 0; }
int typeof_plain(int n) { __typeof__(n ? 1 : 2 && n) y = n; return y; }
int typeof_sized(int n, int (*p)[n]) { __typeof__(*(n ? p : p)) *q = p; return q != 0; }
int elements(void) { int __attribute__((vector_size(16))) v = {0}; return __builtin_vectorelements(v) ? v[0] : 0; }
_Noreturn void die(void);
unsigned long sized(int n, int (*p)[n]) { return sizeof(*(die(), p)); }
