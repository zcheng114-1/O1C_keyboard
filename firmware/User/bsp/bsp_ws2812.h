#ifndef BSP_WS2812_H
#define BSP_WS2812_H

#include <stdint.h>

/* 4 颗 WS2812B，数据线 PB15（SPI2 MOSI），GRB 顺序，默认亮度 90 */
void WS2812B_Init(void);
void WS2812B_SetColor(uint8_t led, uint8_t r, uint8_t g, uint8_t b);
void WS2812B_Update(void);
void WS2812B_Rainbow(void);

/* 亮度 0-255，Rainbow 动画的最大亮度 */
void WS2812B_SetBrightness(uint8_t brightness);
uint8_t WS2812B_GetBrightness(void);

#endif
