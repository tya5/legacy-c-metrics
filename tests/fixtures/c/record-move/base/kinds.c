#ifdef A
struct s {
    int a;
};
#else
union s {
    int a;
    int b;
};
#endif
