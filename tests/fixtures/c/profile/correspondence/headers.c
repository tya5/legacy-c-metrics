#define TYPE int
#define TAKE(x) x
#define ALIAS TAKE
#define DEF(n) int n(void) { return 0; }
#define NAME renamed
#define EMPTY

int direct_type(TYPE x) { return x; }
int mixed_range(ALIAS(int) x) { return x; }
int erased_parameter(EMPTY int x) { return x; }
DEF(generated);
int NAME(void) { return 0; }
int kept(void) { return 1; }
