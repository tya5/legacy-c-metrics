/* ADR-095: the macro that makes the name is not the same in each profile. */
#define ZETA(name) int name
#define ALPHA(name) int name

int plain;
#if defined FIRST
ZETA(made);
#elif defined SECOND
ALPHA(made);
#else
int made;
#endif
