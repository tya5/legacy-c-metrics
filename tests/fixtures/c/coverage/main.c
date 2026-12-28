#include "h.h"

int used(int x) {
    if (x > 0) {
        return twice(x);
    }
    return -x;
}

int never(int x) {
    return x ? 1 : 2;
}

int untouched(int x) {
    return x;
}

int straight(int x) {
    return x + 1;
}

int excluded(int x) {
    return x ? 3 : 4;
}
