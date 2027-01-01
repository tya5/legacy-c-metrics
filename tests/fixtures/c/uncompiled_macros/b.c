#include "macros.h"

int other;
void reset_at(int to, int line) { other = to + line; }

#define BUF other

void step_b(void)
{
#if FEATURE_X
    BUF;
    COUNT;
#endif
    cur_level() = 0;
}
