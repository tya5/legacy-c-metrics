#include "shared.h"
int level;
int mode;
int lost;
int made;
extern int late;
int late;
extern int set = 1;
static int hidden;
extern int hidden;
int step(void) { return ++level + hidden; }
