/* As Clang's <stdarg.h> defines them. */
typedef __builtin_va_list va_list;
#define va_start(ap, param) __builtin_va_start(ap, param)
#define va_end(ap) __builtin_va_end(ap)

int sum(int count, ...) {
    va_list args;
    int total = 0;
    va_start(args, count);
    for (int i = 0; i < count; ++i)
        total += i;
    va_end(args);
    return total;
}

int folded(int x) {
    if (__builtin_constant_p(x) && x > 0)
        return 1;
    return __builtin_constant_p(x ? 1 : 0);
}
