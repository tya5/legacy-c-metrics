extern int total;
static int shared;

static inline int shared_bump(void) { return ++shared; }
static inline int peek(void) { return VIEW; }
