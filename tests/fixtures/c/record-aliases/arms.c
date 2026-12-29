typedef struct { int v; }
#if A
a_t
#else
b_t
#endif
;
typedef struct { int v; }
#if A
end_a_t;
#else
end_b_t;
#endif
typedef struct { int v; } first_t
#if A
, second_t
#endif
;
typedef struct { int v; }
#if A
*
#endif
star_t;
typedef struct { int v; } word_t
#if A
SUFFIX
#endif
;
typedef
#if A
struct { int v; }
#else
struct { long v; }
#endif
shared_t;
#if A
typedef
#endif
struct { int v; } maybe_t;
#if A
static
#endif
struct { int v; } stored;
#if A
typedef int before_t;
#else
typedef long before_t;
#endif
struct { int v; } PACKED after;
#if A
typedef struct { int v; } own_a_t;
#else
typedef struct { int v; } own_b_t;
#endif
