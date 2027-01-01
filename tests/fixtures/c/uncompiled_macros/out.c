#include "macros.h"

#define LATE show_level()

int outside(void)
{
    BUF;
    COUNT;
    return cur_level() + data.level;
}
