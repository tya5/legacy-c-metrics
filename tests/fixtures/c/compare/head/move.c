/* a comment added above */
#ifdef WIDE
long helper(int x) {
    return x;
}
#else
int helper(int x, int y) {
    return x;
}
#endif
