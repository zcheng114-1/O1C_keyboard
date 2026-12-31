#ifndef BSP_SPI_H
#define BSP_SPI_H
#include <stdint.h>

/* SPI2 (PB15) 驱动 WS2812B：2.25 MHz，按 3 bit/位 编码，DMA1 CH5 发送 */
void bsp_spi2_ws2812_init(void);
void bsp_spi2_ws2812_start(const uint8_t *data, uint16_t len);

#endif
