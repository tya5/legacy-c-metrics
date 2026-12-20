void varying_while(int x) {
#if A
    do
#endif
        x++;
    while (x);
}

void varying_case(int x) {
#if A
    switch (x) {
#else
    if (x) {
#endif
#if A
        case 1: return;
#endif
    }
}

void varying_and(int x) {
#if A
    (void)(x
#else
    (void)(
#endif
    &&done);
    done: ;
}

void typedef_decl(int x) { T y = x && 1; }
void typedef_cast(void) { (void)((T) &&label); label: ; }
void statement_expr(int x) { (void)({ if (x) ++x; x; }); }
void complex_declarator(int x) { int a[2] = { x && 1, 0 }; }
void incomplete_do(int x) { do ++x; }
void kept(void) {}
