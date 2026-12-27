int local_max(int x);

static inline int clamp(int x) { return local_max(x); }
