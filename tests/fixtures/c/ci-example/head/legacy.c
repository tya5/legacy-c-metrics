char *gets(char *);

int old_fn(int x)
{
    char buf[8];
    gets(buf);
    if (x > 1) { x++; }
    if (x > 2) { x++; }
    if (x > 3) { x++; }
    if (x > 4) { x++; }
    return x;
}

int new_fn(int x)
{
    char buf[8];
    gets(buf);
    if (x > 1) { x++; }
    if (x > 2) { x++; }
    if (x > 3) { x++; }
    if (x > 4) { x++; }
    return x;
}

int small_fn(int x)
{
    return x + 1;
}
