void twice_defined(void);
void (*later)(void);

void TIM_IRQHandler(void) { twice_defined(); }
void background(void) { later(); }
