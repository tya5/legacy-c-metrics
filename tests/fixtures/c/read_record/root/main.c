#include "found.h"
#include <wrap.h>
#include <ext.h>

#if __has_include("present.h")
#define PRESENT 1
#else
#define PRESENT 0
#endif

#if __has_include(<absent.h>)
#define ABSENT 1
#else
#define ABSENT 0
#endif

int total(void) { return FOUND + WRAP + EXT + PRESENT + ABSENT; }
