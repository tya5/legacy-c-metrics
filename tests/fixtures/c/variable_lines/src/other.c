#define OTHER
#include "shared.h"

int mode;

void set_mode(int value) {
    mode = value;
}

int swap_mode(void) {
    int old = mode;
    mode = 0;
    return old;
}

int other(void) {
    set_mode(1);
    return read_mode();
}
