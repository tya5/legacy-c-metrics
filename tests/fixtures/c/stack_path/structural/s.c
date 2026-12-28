int ext_put(int n);
int lib_call(int n) { return ext_put(n); }
int self_rec(int n) { return n ? self_rec(n - 1) : 0; }
int apply(int (*f)(int)) { return f(1); }
int vla(int n) { return n; }
int to_vla(int n) { return vla(n); }
