#include "key_filter.h"
#include "bsp_adc.h"
#include "ch32v30x.h"

typedef struct {
    uint16_t raw_hist[3];
    int32_t ema_q;
    int32_t baseline_q;
    int32_t prev_ema_q;
    uint8_t baseline_hold;
} filter_t;

static filter_t s_filter[4];
static volatile uint16_t s_ema[4];
static volatile uint16_t s_baseline[4];
static volatile int16_t s_delta[4];
static volatile uint8_t s_initialized;

static uint16_t median3(uint16_t a, uint16_t b, uint16_t c)
{
    uint16_t t;
    if (a > b) { t = a; a = b; b = t; }
    if (b > c) { t = b; b = c; c = t; }
    if (a > b) { t = a; a = b; b = t; }
    return b;
}

static uint16_t process(filter_t *f, uint16_t raw, uint16_t *base, int16_t *delta)
{
    int32_t med_q;
    int32_t delta_q;
    int32_t abs_delta_q;
    int32_t trend_q;
    uint16_t ema;
    uint16_t baseline;

    f->raw_hist[0] = f->raw_hist[1];
    f->raw_hist[1] = f->raw_hist[2];
    f->raw_hist[2] = raw;
    f->prev_ema_q = f->ema_q;
    med_q = (int32_t)median3(f->raw_hist[0], f->raw_hist[1], f->raw_hist[2]) << 8;
    f->ema_q += (med_q - f->ema_q) >> 4;
    delta_q = f->ema_q - f->baseline_q;
    abs_delta_q = (delta_q < 0) ? -delta_q : delta_q;
    trend_q = f->ema_q - f->prev_ema_q;

    if ((f->baseline_hold == 0U) && delta_q > (20 << 8) && trend_q > (1 << 8)) {
        f->baseline_hold = 1U;
    }
    if (f->baseline_hold != 0U && delta_q < (10 << 8)) {
        f->baseline_hold = 0U;
    }
    if (f->baseline_hold == 0U) {
        if (abs_delta_q < (50 << 8)) {
            f->baseline_q += (f->ema_q - f->baseline_q) >> 8;
        } else if (delta_q < -(120 << 8)) {
            f->baseline_q += (f->ema_q - f->baseline_q) >> 6;
        } else if (delta_q < 0) {
            f->baseline_q += (f->ema_q - f->baseline_q) >> 7;
        } else {
            f->baseline_q += (f->ema_q - f->baseline_q) >> 11;
        }
    }

    ema = (uint16_t)(f->ema_q >> 8);
    baseline = (uint16_t)(f->baseline_q >> 8);
    delta_q = (int32_t)ema - (int32_t)baseline;
    if (delta_q > 32767) delta_q = 32767;
    if (delta_q < -32768) delta_q = -32768;
    if (base != 0) *base = baseline;
    if (delta != 0) *delta = (int16_t)delta_q;
    return ema;
}

void key_filter_init(void)
{
    uint8_t i;
    s_initialized = 0U;
    for (i = 0U; i < 4U; ++i) {
        uint16_t seed = bsp_adc_get_raw(i);
        s_filter[i].raw_hist[0] = seed;
        s_filter[i].raw_hist[1] = seed;
        s_filter[i].raw_hist[2] = seed;
        s_filter[i].ema_q = (int32_t)seed << 8;
        s_filter[i].baseline_q = s_filter[i].ema_q;
        s_filter[i].prev_ema_q = s_filter[i].ema_q;
        s_filter[i].baseline_hold = 0U;
        s_ema[i] = seed;
        s_baseline[i] = seed;
        s_delta[i] = 0;
    }
    s_initialized = 1U;
}

void key_filter_tick(void)
{
    uint8_t i;
    if (s_initialized == 0U) return;
    for (i = 0U; i < 4U; ++i) {
        uint16_t base;
        int16_t delta;
        s_ema[i] = process(&s_filter[i], bsp_adc_get_raw(i), &base, &delta);
        s_baseline[i] = base;
        s_delta[i] = delta;
    }
}

uint16_t key_filter_get(uint8_t channel, uint16_t *baseline, int16_t *delta)
{
    if (channel >= 4U) return 0U;
    if (baseline != 0) *baseline = s_baseline[channel];
    if (delta != 0) *delta = s_delta[channel];
    return s_ema[channel];
}

void key_filter_set_baseline(uint8_t channel, uint16_t baseline)
{
    if (channel >= 4U) return;
    __disable_irq();
    s_filter[channel].ema_q = (int32_t)baseline << 8;
    s_filter[channel].baseline_q = s_filter[channel].ema_q;
    s_filter[channel].prev_ema_q = s_filter[channel].ema_q;
    s_filter[channel].baseline_hold = 0U;
    s_ema[channel] = baseline;
    s_baseline[channel] = baseline;
    s_delta[channel] = 0;
    __enable_irq();
}
