#include "api.h"
#include "copied.h"

const int limit = 4;
const int spare = 5;
int two_writers;
int kept_two __attribute__((used));
int kept_only __attribute__((used));
int unused;
int table = 3;
int read_once = 3;
int log_only;
int once;
static int once_static;
static int private_state;
int local_use;
int local_address;
int from_init;
int *from_init_at = &from_init;
int owned;
int passed;
volatile int port;
volatile int reg;
volatile int out;
int dup;

void set_a(void) {
  two_writers = 1;
  kept_two = 1;
  owned = 1;
  copied = 1;
  dup = 1;
}
int get_a(void) { return limit + table + read_once + owned + port; }
void log_a(void) {
  log_only = 1;
  out = 1;
}
int once_a(void) {
  once = 1;
  once_static = 1;
  return once + once_static;
}
void local_set(void) {
  private_state = 1;
  local_use = 1;
}
int local_get(void) { return private_state + local_use; }
void pass_a(void) {
  take(&passed);
  take_reg(&reg);
  take(&local_address);
}
int touch(void) { return local_address + from_init; }
