void one(void) __attribute__((interrupt("IRQ")));
static void two(void);
#define NAME one
#include "link.inc"
#undef NAME
#define NAME two
#include "link.inc"
void (*const table[])(void) = {one, two};
