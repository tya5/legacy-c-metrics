#if defined(__clang__)
int which(int x)
{
    if (x)
        return 1;
    return 0;
}
#else
int which(int x)
{
    return x;
}
#endif

#ifdef __clang_major__
int major(int x)
{
    if (x)
        return 1;
    return 0;
}
#else
int major(int x)
{
    return x;
}
#endif
