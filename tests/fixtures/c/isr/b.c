/* Attributes Clang does not know: whether a function is a handler is unknown. */
__attribute__((bogus)) void odd(void) {}

void plain(void) {}

#pragma clang diagnostic ignored "-Wunknown-attributes"
void hidden(void) __attribute__((bogus));
void hidden(void) {}
