#ifdef HOST
#define PRIVATE
#else
#define PRIVATE static
#endif

PRIVATE int level;

void level_set(void) { level = 1; }
int level_get(void) { return level; }
