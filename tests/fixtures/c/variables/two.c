#define VIEW shared
#include "shared.h"

static const volatile int state = 2;
int twin __attribute__((used));
void one_set(void);

int two_get(void) { return state + total + shared; }

void run(void) { one_set(); }
