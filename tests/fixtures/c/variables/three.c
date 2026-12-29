extern int total;
extern int twin;
extern int missing;
void one_set(void);

int *watch = &total;
void (*hook)(void) = one_set;

int three_get(void) { return twin + missing; }
void three_set(void) { total = 2; }
