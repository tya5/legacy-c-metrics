#include "util.h"

int classify(int c)
{
    CHECK_POSITIVE(c);
    if (c < 10) {
        return 1;
    }
    if (c < 100) {
        return 2;
    }
    if (c < 1000) {
        return 3;
    }
#ifdef LEGACY
    if (c < 10000) {
        return 4;
    }
#endif
    return clamp(c, 0, 5);
}
