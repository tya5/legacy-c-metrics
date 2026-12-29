#include "h.h"

struct slot {
    state_e state;
    char tag;
};

int use(int x) { return twice(x); }
