/* A header read by two translation units (ADR-024). */
#ifdef FAST
#define KIND "FIQ"
#else
#define KIND "IRQ"
#endif

static inline __attribute__((interrupt(KIND))) void vector(void) {}

static inline __attribute__((interrupt("IRQ"))) void same(void) {}
