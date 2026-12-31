#include "shared.h"

int count;
int table[4];
int *const where = &count;

#define GET() count
#define OUTER() GET()
#define ID(e) e
#define CHECK(e) do { if (!(e)) fail(); } while (0)
#define JOIN(a, b) a##b
#define AT(n) table[n]
#define APPLY(m) m(1)
#define ADD(e) (count + (e))

void fail(void);

int direct(void) {
    count = 1;
    count = count + count;
    return count;
}

int argument(void) {
    return ID(ID(count));
}

int replaced(void) {
    return GET();
}

int nested(void) {
    return OUTER();
}

void in_argument(void) {
    CHECK(
        GET() != 0);
}

int by_name(void) {
    return APPLY(
        AT);
}

int pasted(void) {
    return JOIN(cou, nt);
}

int several_lines(void) {
    return ADD(
        1 +
        count);
}

int included(void) {
    int sum = 0;
#include "part.inc"
#include "../sdk/outside.inc"
#include "excluded.inc"
    return sum;
}

int local_static(void) {
    static int *kept = &count;
    return *kept;
}

int uses_mode(void) {
    return read_mode();
}
