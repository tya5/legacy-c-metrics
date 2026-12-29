volatile int reg;
int leaf(int a);
#define NAME first
#include "same.inc"
#undef NAME
#define NAME second
#include "same.inc"
int run(int a)
{
    return first(a) + second(a);
}
