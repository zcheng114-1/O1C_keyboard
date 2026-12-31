#ifndef APP_SCHEDULER_H
#define APP_SCHEDULER_H

#include <stdint.h>
void app_init(void);
void app_loop(void);
void app_adc_block_isr(const uint16_t *block, uint8_t count);

#endif
