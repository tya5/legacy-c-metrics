// ADR-062 fixture: a unit, and read by user.c with FROM_USER. See README.md.
struct target { int x; };
struct other { int y; };
#ifdef FROM_USER
#define PTR struct other
#else
#define PTR struct target
#endif
struct holder { PTR *p; struct target *q; };
