#include "types.h"
#include "excluded.h"
#include "outside.h"
#define NUMBER int
#include "shared.h"

typedef unsigned short u16;
enum mode { READ, WRITE };

struct scalars {
    char plain;
    signed char narrow;
    unsigned char byte;
    _Bool flag;
    float real;
    const volatile u16 half;
    long wide;
    const char *const text;
    int (*callback)(void);
    _Complex float pair;
    unsigned bits : 3;
    enum mode access : 2;
};

#define MADE struct made { int a; }
#define HIDDEN enum hidden { H }

struct nested {
    struct point at;
    union word word;
    state_t state;
    _Atomic(struct rgb) color;
    struct outside out;
    enum outside_mode out_mode;
    struct excluded left_out;
    MADE made;
    HIDDEN hidden;
    struct { int a; } unnamed;
    union { int b; };
};

struct arrays {
    u16 grid[2][3];
    struct point corners[4];
    char *names[2];
    int none[0];
    char tail[][4];
};

enum big { NEGATIVE = -1, BEYOND = 0x100000000 };
enum top { TOP = 0xffffffffffffffff };

#define COLORS X(RED) X(GREEN)
enum color {
#define X(name) name,
    COLORS
#undef X
};

#ifdef __arm__
enum arm_only { ARM = 3 };
#endif
