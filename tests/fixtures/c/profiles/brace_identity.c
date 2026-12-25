/* ADR-022: a definition is identified by where its body braces are written;
 * its name may come from a macro. Profiles define SUFFIX (a or b). */
#define TASK_FUNCTION(name, param) void name(void *param)
#define DECLARE(name) int name##_impl(int x)
#define CAT2(a, b) a##_##b
#define CAT(a, b) CAT2(a, b)
#define VARIANT(name) int CAT(name, SUFFIX)(void)
#define NAME(f) CAT(f, SUFFIX)
#define CHECK(x) if (x) return

static TASK_FUNCTION(idle, arg) {
    CHECK(arg);
    while (arg)
        break;
}

DECLARE(stop) {
    return x ? 1 : 0;
}

VARIANT(run) {
    return 0;
}

int NAME(f)(void) {
    return 0;
}
