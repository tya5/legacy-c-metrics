#define TAG 1
#include "tagged.h"
#include "util.h"

int a(int v) { return clamp(v) + tag() + LEVEL; }
