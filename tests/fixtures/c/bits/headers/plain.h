/* The same in every unit. */
typedef signed char int8_t;

int8_t small;
int wide;

struct pair {
  unsigned lo : 4;
  unsigned hi : 4;
};

static inline int swap(int v) { return (v << 4) | (v >> 4); }
