/* A header read by two translation units (ADR-024). */
typedef unsigned int uint32_t;

typedef struct {
  volatile uint32_t ODR;
} GPIO_TypeDef;

static inline void set(GPIO_TypeDef *g) { g->ODR = 1; }
