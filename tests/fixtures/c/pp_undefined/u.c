#define ON 1
#define ID(x) (x)
#define INDIRECT HIDDEN

#if defined(GUARDED) && GUARDED
int guarded;
#endif
#if ON || SKIPPED
int on;
#endif
#if ALONE
int alone;
#endif
#if ID(ARGUMENT)
int argument;
#endif
#if INDIRECT
int indirect;
#endif
#pragma clang diagnostic ignored "-Wundef"
#if AFTER_PRAGMA
int after_pragma;
#endif
#pragma clang diagnostic error "-Wundef"
#if AFTER_ERROR
int after_error;
#endif
