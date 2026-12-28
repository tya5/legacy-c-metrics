int leaf(int x) { return x + 1; }
static int fixed(int x) { return x * 2; }
int vla(int n) { int a[n]; a[0] = n; return a[0]; }
int bounded(int n) { return n; }
int nosu(int n) { return n - 1; }
