#include "macros.h"

struct state data;
static int count;

#define BUF data

#undef reset
void reset(int to) { count = to; }

void step_a(void)
{
#if FEATURE_X
    cur_level() = 1;
    show_level();
    PING;
    SET(count, 1);
    COUNT = 2;
    reset(0);
    PICK;
    BUF;
    LATE;
#endif
}
