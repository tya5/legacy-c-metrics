struct padded { char c; int i; char d; };
struct words { char c; long l; void *p; double d; };
struct __attribute__((packed)) packed { char c; int i; };
struct __attribute__((aligned(16))) aligned_to { char c; };
#pragma pack(push, 2)
struct pragma_pack { char c; int i; };
#pragma pack(pop)
struct bits { unsigned a : 3; unsigned : 5; unsigned b : 4; unsigned : 0; unsigned c : 9; int plain; };
struct outer {
    char tag;
    struct { short x; int y; };
    union { int i; char b[6]; } u;
};
struct flexible { int n; short tail[]; };
struct empty { };
#ifdef NEVER
struct gone { int a; };
#endif
