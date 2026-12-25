/* As <stddef.h> and a port's portMEMORY_BARRIER define them. */
#define offsetof(type, member) __builtin_offsetof(type, member)
#define BARRIER() __asm volatile ("" ::: "memory")

struct pair { int a; int b[4]; };

int barrier(int x) {
    if (x)
        BARRIER();
    return x;
}

int operand(int x) {
    __asm volatile ("" : : "r"(x ? 1 : 2));
    return x;
}

int offset(int i) {
    return (int)offsetof(struct pair, b[i ? 1 : 2]);
}

int local(int x) {
    struct { int a; } s;
    s.a = x;
    return s.a > 0 ? 1 : 0;
}
