/* ADR-020: attributes are properties of a declaration, with no point; their
 * arguments are not counted. Compiled for an ELF target (see README). */
#define ADDRESS_SPACE __attribute__((address_space(1)))

void handler(void) __attribute__((naked));
void handler(void) {
    __asm volatile ("");
}

int hook(int x) __attribute__((weak));
int hook(int x) {
    return x ? 1 : 0;
}

static int kept(int x) __attribute__((used));
static int kept(int x) {
    if (x)
        return 1;
    return 0;
}

int placed(int x) __attribute__((section("x")));
int placed(int x) {
    return x;
}

int buffered(int x) {
    int buffer[4] __attribute__((aligned(sizeof(int) > 4 ? 16 : 8)));
    buffer[0] = x;
    return buffer[0];
}

static void release(int *p) {
    *p = 0;
}

int scoped(int x) {
    int guard __attribute__((cleanup(release))) = x;
    return guard > 0 ? guard : 0;
}

int pass(int x, int ADDRESS_SPACE *p) {
    switch (x) {
    case 0:
        x = *p;
        __attribute__((fallthrough));
    default:
        return x;
    }
}
