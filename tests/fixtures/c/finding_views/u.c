// ADR-069 fixture: a unit, and read by user.c. See README.md.
char *gets(char *);
#ifdef FROM_USER
void g(char *b) { gets(b); }
#endif
void f(char *b) { gets(b); }
