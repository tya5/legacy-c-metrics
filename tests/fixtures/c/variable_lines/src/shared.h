extern int mode;
#define MODE() mode

static inline int read_mode(void) {
#ifdef OTHER
    return mode;
#else
    return MODE();
#endif
}
