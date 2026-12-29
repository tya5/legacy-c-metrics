#include "h.h"

unsigned char read_byte(void);
state_fn *handler;

/* Accepted only where state_e is one byte wide, as unsigned char is. */
void init(void) { handler = read_byte; }
