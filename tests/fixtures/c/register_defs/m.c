/* ADR-071: register accesses by registered type and variable names. */
typedef unsigned int uint32_t;

typedef struct {
  volatile uint32_t MODER;
  volatile uint32_t ODR;
} GPIO_TypeDef;
#define GPIOA ((GPIO_TypeDef *)0x40020000u)

typedef struct {
  volatile uint32_t CNT;
} TIM_Block;
typedef TIM_Block Timer;

struct spi_regs {
  uint32_t DR;
};

extern volatile uint32_t PORTA;
volatile uint32_t *const UART_DR = (volatile uint32_t *)0x4000C000u;

void gpio_on(void) {
  GPIO_TypeDef *gpio = GPIOA;
  gpio->ODR = 1;
}

void timer_reset(Timer *t) { t->CNT = 0; }

void spi_send(struct spi_regs *spi, uint32_t c) { spi->DR = c; }

void port_set(void) { PORTA = 1; }

void uart_put(uint32_t c) { *UART_DR = c; }

void direct(void) { GPIOA->MODER = 1; }

void plain(volatile uint32_t *p) { *p = 1; }
