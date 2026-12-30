#include "shared.h"

#undef mem_free
void mem_free(void *p) { mem_free_(p, 0); }

static int count;

int next(void)
{
#if FEATURE_X
    count = level;
#endif
    return count;
}
