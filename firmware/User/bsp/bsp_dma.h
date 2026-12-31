#ifndef BSP_DMA_H
#define BSP_DMA_H
#include <stdint.h>

void bsp_dma_init(void);

/* DMA1 CH5 → SPI2 TX，正常模式，供 WS2812B 帧发送 */
void bsp_dma_spi2_tx_init(void *buffer, uint16_t length);

#endif
