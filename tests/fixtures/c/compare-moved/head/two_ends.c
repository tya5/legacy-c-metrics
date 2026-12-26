int pick(int x) {
#if A
    if (x) {
#endif
    x = 1;
}
#if !A
int tail(int x) {
#endif
    x += 2;
    return x;
}
