typedef int *int_ptr;
typedef int row_t[3];

struct hidden {
    int_ptr p;
    row_t r;
};

struct ptrs {
    int (*p)[3];
};

struct deep {
    int **(*q)[2];
    int grid[2][3];
};

struct leaf { int v; };
struct mid { struct leaf l; struct leaf ls[2]; };
struct top { struct mid m; struct top *next; };

struct anon {
    int x;
    struct { int y; int z; };
    union { int i; float f; } u;
};

struct armed {
#ifdef WIDE
    long wide;
    long wider;
#else
    int narrow;
#endif
    int always;
};

#ifdef NEVER
struct gone { int g; };
#endif

#define MAKE(n) struct n { int m; }
MAKE(made);

int use(void) {
    struct local { char c[4]; } l = {{0}};
    return l.c[0];
}
