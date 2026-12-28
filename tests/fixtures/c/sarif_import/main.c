#include "h.h"
int run(int *p) {
    int x = *p;
    return x + helper(x);
}

int other(void) {
    return 0;
}
