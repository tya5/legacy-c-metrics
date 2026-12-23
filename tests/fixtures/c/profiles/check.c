#define CHECK(p) if (!(p)) return 0
int check(int x) {
#if ENABLE_EXTRA
    if (x > 5) return 1;
#endif
    CHECK(x);
    return 0;
}
