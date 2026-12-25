#include "local_bool.h"

#define ADDRTYPE_ARG(x) , x

bool positive(int x) {
    return x > 0 ? true : false;
}

int lookup(const char *name ADDRTYPE_ARG(int type)) {
    if (name && type)
        return 1;
    return 0;
}
