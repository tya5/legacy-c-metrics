#define VERSION 3
#define SQUARE(x) ((x) * (x))
#define VERSION 4
#undef VERSION
#if defined(FEATURE_A) && FEATURE_B
#define IN_IF_ARM 1
#elif defined FEATURE_A || LEVEL > 2
#define IN_ELIF_ARM 2
#else
#define SQUARE(x) ((x) + (x))
#endif
#ifdef FEATURE_A
#define \
    CONTINUED 1
#endif
#ifndef LEVEL
#define LEVEL 0
#endif
#if __has_include(<a.h>) && !defined(NO_A)
int a_available;
#elif __has_include("b.h") || VERSION == 4
int b_available;
#endif
#if X && Y || X
#endif
int f(void) { return SQUARE(VERSION); }
