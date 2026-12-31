#ifndef BSP_ADC_H
#define BSP_ADC_H

#include <stdint.h>

void bsp_adc_init(void);
void bsp_adc_start(void);
uint16_t bsp_adc_get_raw(uint8_t channel);
void bsp_adc_get_raw_codes(uint16_t *values, uint8_t count);
uint16_t bsp_adc_get_oversampled(uint8_t channel, uint8_t samples);
uint32_t bsp_adc_get_block_count(void);
void bsp_adc_debug_dump(const char *tag);

#endif
