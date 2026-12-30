enum differs {
    FIRST,
#ifdef EXTRA
    ADDED,
#endif
    SECOND
};
struct retyped {
    int same;
    NUMBER value;
};
#ifdef NEVER
enum gone { GONE };
#endif
