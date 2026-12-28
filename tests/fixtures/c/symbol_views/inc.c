extern int counter2;
#ifdef FROM_USER
int bump(void) { return counter2 + 1; }
#else
int bump(void) { return 0; }
#endif
