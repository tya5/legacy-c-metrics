/* A header read by two translation units (ADR-024). */
static inline int clamp(int v) {
#ifdef LIMIT
  if (v > 9)
    return 9;
#endif
  return v;
}

static inline int same(int v) { return v; }
