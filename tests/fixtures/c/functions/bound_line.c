int one(int x) {
#if __LINE__ > 1
    if (x) {
#endif
#if __LINE__ > 1
    }
#endif
    return x;
}

int two(int y) {
#if __LINE__ > 1
    if (y) {
#endif
#if __LINE__ > 1
    }
#endif
    return y;
}
