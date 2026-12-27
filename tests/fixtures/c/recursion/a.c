int ext(int n);
int loop_c(int n);

int leaf(int n) { return n; }

int direct(int n) { return n ? direct(n - 1) + direct(n - 2) : 0; }

int ping(int n);
int pong(int n);
int pung(int n);

int ping(int n) { return pong(n); }
int pong(int n) { return pung(n); }
int pung(int n) { return n ? ping(n - 1) + leaf(n) : 0; }

int entry(int n) { return ping(n) + direct(n) + ext(n); }

static int countdown(int n) { return n ? countdown(n - 1) : 0; }
int use_countdown(int n) { return countdown(n); }

int via_pointer(int (*fp)(int), int n) { return fp(n); }
int apply(int n) { return via_pointer(apply, n); }
int fp_rec(int n) {
  int (*f)(int) = fp_rec;
  return n ? f(n - 1) : 0;
}

int chosen(int n) { return __builtin_choose_expr(1, chosen(n - 1), 0); }

int amb(int n) { return loop_c(n); }

int twin(int n) { return n; }
