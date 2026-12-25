#include "guard.h"
enum { early = MODE };
#define MODE 1
#define PICK_B
#include "select.h"
#include "conf.h"

int b(void) { return MODE + LEVEL; }
