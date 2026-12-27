#define TAG 2
#include "tagged.h"
#include "util.h"

int c(int v) { return clamp(v) + LIMIT + SCALE(v) + tag(); }
