#define VIEW total
#include "shared.h"

static int state;
int total;
int twin;

void one_set(void) {
  state = 1;
  total = 1;
}

int one_get(void) { return state + twin; }
