#include "util.h"
int leaf(int n) { return n; }
int mid(int n) { return leaf(n) + 1; }
int big(int n) { return n; }
int widest(int n) { return mid(n) + big(n); }
int via_header(int n) { return wrap(n) + leaf(n); }
int lonely(int n) { return n; }
int ext_put(int n);
int lib_call(int n) { return ext_put(n); }
int to_lib(int n) { return lib_call(n); }
int self_rec(int n) { return n ? self_rec(n - 1) : 0; }
int to_rec(int n) { return self_rec(n); }
int apply(int (*f)(int)) { return f(1); }
int to_apply(void) { return apply(leaf); }
int nosu(int n) { return n; }
int to_nosu(int n) { return nosu(n); }
int vla(int n) { return n; }
int to_vla(int n) { return vla(n); }
int to_differ(int n) { return differ(n); }
int all_three(int n) { return differ(n) + nosu(n) + vla(n); }
int two_kinds(int n) { return differ(n) + nosu(n); }
int lib_and_vla(int n) { return lib_call(n) + vla(n); }
int rec_and_lib(int n) { return self_rec(n) + lib_call(n); }
int nosu_rec(int n) { return n ? nosu_rec(n - 1) : 0; }
