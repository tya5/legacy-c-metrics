#define LIMIT 3
#define CHECK(x) ((x) > 0)

int twice(int x);

void empty(void) {}

int ptr(int *p, int k)
{
    return *p * k;
}

int paren(int a, int b)
{
    if (a)
        return (a + b) * twice(b);
    return 0;
}

int pick(int c)
{
    return c ? 0x10 : 16;
}

unsigned suffix(void) { return 16 + 16u; }

int arms(int x)
{
#if A
    return x + 1;
#else
    return x - 1;
#endif
}

int macro(int v)
{
    return CHECK(v) + LIMIT;
}

int member(struct pair *p, int i)
{
    return p->v[i] + p->w.n;
}

int lits(char c)
{
    return c == 'a' || c == '\x61' || sizeof("ab") == sizeof("a\x62");
}

long widen(int a) { return (long)a; }
