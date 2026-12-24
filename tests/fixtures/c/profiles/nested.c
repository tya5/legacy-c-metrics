#define IS_POS(x) ((x) > 0)
#define CHECK(x) if (IS_POS(x) && (x) < 10) return 1

int nested(int v) {
    CHECK(v);
    return 0;
}

int argument(int a, int b) {
    CHECK(a && b);
    return 0;
}
