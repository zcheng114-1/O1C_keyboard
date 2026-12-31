#ifndef KEY_FILTER_H
#define KEY_FILTER_H

#include <stdint.h>

void key_filter_init(void);
void key_filter_tick(void);
uint16_t key_filter_get(uint8_t channel, uint16_t *baseline, int16_t *delta);
void key_filter_set_baseline(uint8_t channel, uint16_t baseline);

#endif
