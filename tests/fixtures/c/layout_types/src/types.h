struct point { short x, y; };
struct rgb { unsigned char r, g, b; };
union word { int i; float f; };
typedef enum { OFF, ON = 5, LAST } state_t, state_alias_t;
