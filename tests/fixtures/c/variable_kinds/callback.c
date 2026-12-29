void (*hook)(void);

void DMA_IRQHandler(void) { hook(); }
