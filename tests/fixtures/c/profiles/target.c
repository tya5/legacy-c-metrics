int pick(int x) {
#if defined(__arm__)
    if (x > 1) return 2;
    if (x) return 1;
#else
    if (x) return 1;
#endif
    return 0;
}
