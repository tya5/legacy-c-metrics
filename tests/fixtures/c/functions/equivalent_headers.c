int
#if A
const
#else
const
#endif
#if B
const
#else
const
#endif
#if C
const
#else
const
#endif
#if D
const
#else
const
#endif
#if E
const
#else
const
#endif
#if F
const
#else
const
#endif
#if G
const
#else
const
#endif
f(void) { return 0; }
int kept(void) { return 1; }
#if A
int alternate
#else
int alternate
#endif
(void) { return 2; }
