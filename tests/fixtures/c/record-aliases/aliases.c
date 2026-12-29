typedef struct { int v; } a_t, *p_t;
typedef struct tag { int v; } tag_t;
typedef struct { int v; } *q_t, r_t[4], (*f_t)(void), g_t(int), last_t, last_t;
struct plain { int v; };
struct { int v; } variable;
struct { int v; } typedef late_t;
typedef struct {
    struct { int x; } in;
    struct inner { int y; } *link;
} outer_t;
typedef struct __attribute__((packed)) { int v; } __attribute__((aligned(4))) attr_t;
typedef struct { int v; } PACKED macro_t;
typedef struct { int v; } PACKED *pointer_t;
typedef struct { int v; } const cv_t;
typedef union { int v; } [[maybe]] std_t;
typedef __typeof__(struct { int v; }) enclosed_t;
typedef struct only { int v; };
static int use(struct arg { int v; } *arg)
{
    typedef struct { int v; } local_t;
    local_t local = {1};
    return local.v + arg->v;
}
