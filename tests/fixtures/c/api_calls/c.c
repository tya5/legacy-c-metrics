int os_wait(int handle);

int chosen(void) { return __builtin_choose_expr(1, os_wait(0), 0); }
