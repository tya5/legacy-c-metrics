#if A
int pick(int x) {
    if (x > 0) return 1;
    x += 1;
    return x;
}
#else
int pick(int x) {
    if (x < 0) return 2;
    return -x;
}
#endif
