extern volatile int reg;
int leaf(int a);
int ext_b(int a);
#define NAME third
#include "same.inc"
int call_b(int a)
{
    return ext_b(a) + third(a);
}
