/* A header read by two translation units (ADR-024). */
extern volatile unsigned int ready;

static inline void kick(void) {
#ifdef LATE
  ready = 0u;
#endif
  ready = 1u;
#ifndef LATE
  ready = 0u;
#endif
}

static inline unsigned int same(void) { return ready; }
