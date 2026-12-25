#ifdef FAST
int mode(void) { return 1; }
#elifdef SMALL
int mode(void) { return 2; }
#elifndef PLAIN
int mode(void) { return 3; }
#else
int mode(void) { return 4; }
#endif
