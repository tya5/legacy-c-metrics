#include "api.h"
#include "copied.h"

int dup;

void set_b(void) {
  two_writers = 2;
  kept_two = 2;
  copied = 2;
}
int get_b(void) { return two_writers + table + owned + passed + port + reg; }
