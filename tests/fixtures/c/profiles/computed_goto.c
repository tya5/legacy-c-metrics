void dispatch(int *out, int x) {
    void *next = &&first;
    goto *(x ? next : &&second);
first:
    *out = 1;
    return;
second:
    *out = 2;
}
