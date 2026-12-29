#define HEAD static int made_a(void)
#include "only.inc"
#undef HEAD
#define HEAD static int made_b(void)
#include "only.inc"
int use_made(void)
{
    return made_a() + made_b();
}
