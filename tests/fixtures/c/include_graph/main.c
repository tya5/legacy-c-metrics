#include "a.h"
#include "self.h"
#ifdef EXTRA
#include "extra.h"
#endif
int main(void) { return a() + b() + self() + PORT; }
