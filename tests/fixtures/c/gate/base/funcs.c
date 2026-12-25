int steady(int x)
{
    if (x > 1) { x++; }
    if (x > 2) { x++; }
    if (x > 3) { x++; }
    return x;
}

int grew(int x)
{
    if (x > 1) { x++; }
    if (x > 2) { x++; }
    if (x > 3) { x++; }
    if (x > 4) { x++; }
    return x;
}

int shrunk(int x)
{
    if (x > 1) { x++; }
    if (x > 2) { x++; }
    if (x > 3) { x++; }
    if (x > 4) { x++; }
    if (x > 5) { x++; }
    return x;
}

int fixed(int x)
{
    if (x > 1) { x++; }
    if (x > 2) { x++; }
    if (x > 3) { x++; }
    if (x > 4) { x++; }
    return x;
}

int crossed(int x)
{
    if (x > 1) { x++; }
    if (x > 2) { x++; }
    return x;
}
