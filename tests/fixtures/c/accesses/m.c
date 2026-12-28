/* ADR-065: volatile and register (MMIO) accesses. */
typedef unsigned int uint32_t;

typedef struct {
  volatile uint32_t MODER;
  volatile uint32_t ODR;
  uint32_t PLAIN;
} GPIO_TypeDef;

#define PERIPH_BASE 0x40000000u
#define GPIOA_BASE (PERIPH_BASE + 0x20000u)
#define GPIOA ((GPIO_TypeDef *)GPIOA_BASE)
#define RCC_CR (*(volatile uint32_t *)0x40021000u)
#define LED_ON() (GPIOA->ODR = 1u)
#define TOGGLE(r) ((r) = (r) ^ 1u)
#define TWICE(r) ((r)++, (r)++)

struct status {
  int ready;
  int count;
};

volatile uint32_t ticks;
volatile struct status flags;
uint32_t plain;

uint32_t cmsis(void) {
  GPIOA->ODR = 1u;
  GPIOA->PLAIN = 2u;
  return GPIOA->MODER;
}

void fixed(void) {
  *(volatile uint32_t *)0x40021000u = 5u;
  *(volatile uint32_t *)0 = 0u;
  RCC_CR |= 1u;
}

uint32_t table(int i) {
  ((volatile uint32_t *)0x40010000u)[i] = 0u;
  return ((uint32_t *)0x40010000u)[2];
}

void through_pointer(void) {
  volatile uint32_t *reg = (volatile uint32_t *)0x40020000u;
  *reg = 1u;
  reg[1] |= 2u;
}

int poll(void) {
  flags.count++;
  ticks = ticks + 1u;
  plain = 3u;
  return flags.ready;
}

void counters(void) {
  ticks += 2u;
  ++ticks;
  ticks--;
}

void macros(void) {
  LED_ON();
  TOGGLE(ticks);
  TWICE(ticks);
}

void included(void) {
#include "body.inc"
}

unsigned long in_sizeof(void) {
  return sizeof(ticks) + sizeof(GPIOA->ODR) + sizeof(RCC_CR = 1u);
}

int none(int a) {
  plain = 1u;
  return a + 1;
}

void arithmetic(volatile uint32_t *p, int i) {
  *((volatile uint32_t *)0x40030000u + 1) = 1u;
  *(i + (volatile uint32_t *)0x40030000u) = 2u;
  *((volatile uint32_t *)0x40030000u - i) = 3u;
  *(p + 1) = 4u;
}
