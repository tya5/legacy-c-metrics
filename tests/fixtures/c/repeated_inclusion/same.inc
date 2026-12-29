static int NAME(int a)
{
    reg = a;
    if (a > 0) {
        return leaf(a);
    }
    return 0;
}
