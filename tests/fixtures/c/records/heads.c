#define PACKED __attribute__((packed))
#define ALIGN(n) __attribute__((aligned(n)))

struct PACKED tag1 { int a; };

struct ALIGN(4) tag2 { int b; int c; };

typedef struct PACKED { int d; } packed_anon_t;

struct A B { int e; };

struct holder {
    int first;
    struct { int g; };
    struct T { int h; };
};

struct unsure {
    int k;
    struct A B { int l; };
};

struct ordinary make(int a)
{
    struct ordinary o = { a };
    return o;
}
