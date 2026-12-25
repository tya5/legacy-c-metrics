/* As Clang's <stdarg.h> defines them. */
typedef __builtin_va_list va_list;
#define va_start(ap, param) __builtin_va_start(ap, param)
#define va_arg(ap, type) __builtin_va_arg(ap, type)
#define va_end(ap) __builtin_va_end(ap)

int pick(int second, ...) {
    va_list first, other;
    va_start(first, second);
    va_start(other, second);
    int value = va_arg(*(second ? &other : &first), int);
    va_end(first);
    va_end(other);
    return value;
}

void resume(void **next, int x) {
again:
    *next = x ? &&again : 0;
}

int jump(int x) {
    __asm goto ("" : : "r"(x) : : out);
    return 1;
out:
    return 0;
}
