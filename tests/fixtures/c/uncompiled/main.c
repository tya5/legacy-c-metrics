#include "shared.h"

int level;
static int count;

int idle(void) { return count; }

void step(int n, struct box *b)
{
    TRACE(level); /* level */
#if FEATURE_X
    level = n;
    idle();
    b->level = n;
#endif
#ifdef FEATURE_Q
    count = n;
#endif
    BUMP();
    mem_free("level");
}

unsigned long size(void) { return sizeof level; }

int copy(struct box *b)
{
    int level = b->level;
    return level;
}

#if FEATURE_X
int mode(int deep)
#else
int mode(void)
#endif
{
    return level;
}
