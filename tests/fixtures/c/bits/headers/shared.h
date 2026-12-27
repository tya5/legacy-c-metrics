/* Read by two units that differ in WIDE and in KIND (ADR-024). */
typedef unsigned int uint32_t;
typedef int plain_t;

KIND field_value;
int other_value;

struct hdr {
  unsigned a : 1;
#ifdef WIDE
  unsigned b : 1;
#endif
};

static inline int clamp(int v) {
#ifdef WIDE
  return v & 1 | 2;
#else
  return v & 1;
#endif
}
