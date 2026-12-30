#include "shared.h"

int outside(struct box *b)
{
    return level + b->level + count + mode() + errors;
}
