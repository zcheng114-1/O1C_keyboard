#ifndef BSP_CLOCK_H
#define BSP_CLOCK_H
#include <stdint.h>
void bsp_clock_init(void);
void bsp_systick_init(void);
uint32_t bsp_millis(void);
void bsp_delay_ms(uint32_t ms);
#endif
