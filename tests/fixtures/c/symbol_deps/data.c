int counter;
int limit = 10;
static int hidden;
int *cursor = &counter;

int bump(void) {
  static int calls;
  calls++;
  hidden++;
  return ++counter;
}
