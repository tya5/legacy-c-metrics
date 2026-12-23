int common(void);
int a, n;
void update(void) {
    if (common()) {}
#if TARGET_A
    if (a) {}
#else
    for (int i = 0; i < n; ++i) {}
#endif
}
