static int NAME(int a)
{
#ifdef EXTRA
    if (CHECK(a)) {
        return EXTRA;
    }
#endif
    if (a > 0) {
        return a;
    }
    return 0;
}
