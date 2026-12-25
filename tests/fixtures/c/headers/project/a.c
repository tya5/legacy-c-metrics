#define WIDE 1
#define ONLY_A
#include "include/shared.h"
#include <vendor.h>

int a(int x) { return same(x) + varies(x) + only_a(x) + vendor(x) + get_1(); }
