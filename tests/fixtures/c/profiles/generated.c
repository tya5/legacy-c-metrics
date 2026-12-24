#define GETTER(n) int get_##n(void) { return n ? 1 : 0; }

int a = 1;
int b = 0;

GETTER(a)
GETTER(b)
