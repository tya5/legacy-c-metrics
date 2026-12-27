struct plain {
    int a, b;
    char *name;
    char **names;
    unsigned flags : 3;
    int : 5;
    unsigned : 0;
    int grid[2][3];
    int open[];
};

struct handler {
    void (*on_event)(int *code, char **text);
    int (*table[4])(void);
    char *(*lookup)(const char *key);
#if FEATURE_A
    long long counter;
#else
    short counter;
    int extra[8][8][2];
#endif
};

struct outer {
    int id;
    struct {
        int x;
        int y;
    };
    union {
        int i;
        float f;
    } value;
    struct inner {
        char c;
    } first, second;
    struct inner *link;
    struct tagged_only {
        int q;
    };
};

typedef struct { int v; } anon_t;

struct empty {};

struct __attribute__((packed)) packed_t { char c; int i; };

struct wire {
    PACK_FIELD(unsigned char, ver);
    _Static_assert(sizeof(int) == 4, "int");
    int len;
};

struct fwd;
struct fwd *pf;
enum color { RED, GREEN };
struct plain make(void);

static int use(void)
{
    struct local { int k[3]; } l = {{1, 2, 3}};
    return l.k[0];
}
