int f(int a) {
    if (a) return 1;
#ifdef WIDE
    if (a > 1) return 2;
#endif
    return 0;
}
