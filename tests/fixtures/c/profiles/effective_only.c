/* ADR-020: effective_only functions across build profiles. S does not take a
 * parenthesized declarator name (unsupported_source_function_declarator), so
 * these definitions have no source function. */
#define VALUE 1
#define DEFINE(name) int name(void) { return VALUE ? 1 : 0; }

int (both)(int x) {
#if WIDE
    if (x > 0)
        return 2;
#endif
    return x ? 1 : 0;
}

#if WIDE
int (wide)(int x) {
    return x;
}
#endif

DEFINE(generated)
