int same;
int state;

void state_set(void) { state = 1; }
#ifdef OLD
int gone;
#else
int fresh;
int state_get(void) { return state; }
#endif
