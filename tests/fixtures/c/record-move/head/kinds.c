/* a line inserted above */
#ifdef A
struct s {
    int a;
};
#else
union s {
    int a;
    int b;
    int c;
};
#endif
