#include <choice.h>
#if ENABLE
int chosen = OUTER(2);
#else
int chosen = 0;
#endif
