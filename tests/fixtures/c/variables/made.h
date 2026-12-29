/* The unit decides whether, and by which macro, the name is made. */
#if defined ALPHA
static int ALPHA(shared_name);
#elif defined ZETA
static int ZETA(shared_name);
#else
static int shared_name;
#endif
