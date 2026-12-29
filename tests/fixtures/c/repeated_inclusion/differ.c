#define CHECK(x) ((x) > 1 && (x) < 9)
#define NAME plain
#include "differ.inc"
#undef NAME
#define NAME extra
#define EXTRA 7
#include "differ.inc"
int use(int a)
{
    return plain(a) + extra(a);
}
