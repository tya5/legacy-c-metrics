struct node {
    struct node *next;
};
typedef struct node node_t;
typedef unsigned int uint;

int sink(int);
#define CHECK(x) sink(x)
#define TRACE(x)
#define GUARD(x) if (x) { sink(x); }

int declarations(int n)
{
    int a, b;
    int c = n;
    struct pt { int x; int y; } p;
    int table[2] = { 1, 2 };
    struct { int a[2]; } v = { { 1, 2 } };
    enum { LOW, HIGH } level;
    a = b = c;
    return a + table[0] + p.x + v.a[0] + level;
}

int control(int n)
{
    int r = 0;
    if (n > 0)
        r = 1;
    else if (n < 0) {
        r = 2;
        r += 1;
    } else
        ;
    switch (n) {
    case 0:
        r = 0;
        break;
    case 1:
    default:
        r = 3;
    }
    while (r > 10)
        r--;
    do {
        r++;
    } while (r < 5);
    return r;
}

int loops(struct node *head, int n)
{
    int i, s = 0;
    for (i = 0; i < n; i++)
        s += i;
    for (int j = 0; j < n; j++) {
        if (j == 3)
            continue;
        if (j == 7)
            break;
        s += j;
    }
    for (unsigned long k = 0, m = 4; k < m; k++)
        ;
    for (uint u = 0; u < 2; u++)
        s += u;
    for (struct node *p = head; p; p = p->next)
        s++;
    for (node_t *q = head; q; q = q->next)
        s++;
    for (;;)
        goto out;
out:
    return s;
}

int blocks(int n)
{
    {
        {
            n++;
        }
    }
    ;
    return n;
}

void empty(void)
{
}

void machine(int *p)
{
    __asm__ volatile ("" ::: "memory");
    *p = 0;
}

void macros(int n)
{
    CHECK(n);
    TRACE(n);
    if (n)
        CHECK(n + 1);
    GUARD(n)
}

int arms(int n)
{
#if A
    if (n)
        n = 1;
#else
    n = 2;
    n = 3;
#endif
    return n;
}

int partial(int n)
{
#ifdef CHECKED
    if (n < 0)
#endif
        n = 0;
    return n;
}

int roles(void)
{
#if FLAG
    {
#else
    int a[] = {
#endif
    };
    return 0;
}

int unknown(int n)
{
    int r = ({ int t = n; t + 1; });
    return r;
}

int kept(void)
{
    return 1;
}
