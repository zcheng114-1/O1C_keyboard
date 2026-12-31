#include "bsp_ws2812.h"
#include "board.h"
#include "bsp_clock.h"
#include "bsp_dma.h"
#include "bsp_spi.h"
#include "ch32v30x_dma.h"

#define WS2812B_LED_COUNT        BOARD_WS2812_LED_COUNT
#define WS2812B_BYTES_PER_LED    9U   /* 24 bit x 3 SPI bit / 8 */
#define WS2812B_DATA_BYTES       (WS2812B_LED_COUNT * WS2812B_BYTES_PER_LED)
/* SPI2 = 2.25 MHz，1 字节 3.56 µs；16 字节 = 56.9 µs 低电平复位 */
#define WS2812B_RESET_BYTES      16U
#define WS2812B_FRAME_BYTES      (WS2812B_DATA_BYTES + WS2812B_RESET_BYTES)

#define WS2812B_BREATH_FRAME_MS    3U     /* 333 Hz 高频刷新，用于 16-bit 时间抖动（>400Hz WS2812 2.5ms 周期） */
#define WS2812B_BREATH_HALF_STEPS  833U   /* 833 × 3 ms ≈ 2.5 s 单程呼吸 */
#define WS2812B_OFF_HOLD_FRAMES    167U   /* 167 × 3 ms ≈ 0.5 s 熄灭停顿 */
#define WS2812B_DEFAULT_BRIGHTNESS 90U
#define WS2812B_HUE_MAX            1536U  /* 6 段 × 256 步，色环首尾完全无接缝 */

/* CIE 1931 感知亮度 33 点查表（输入 0..65535，输出线性光强 0..65535，最大误差 <0.13 LSB） */
static const uint16_t s_cie1931_lut[33] = {
    0U,     227U,   453U,   686U,   972U,   1328U,  1762U,  2281U,
    2894U,  3607U,  4429U,  5367U,  6429U,  7623U,  8956U,  10436U,
    12071U, 13868U, 15835U, 17980U, 20310U, 22833U, 25558U, 28490U,
    31639U, 35012U, 38616U, 42460U, 46550U, 50895U, 55503U, 60380U,
    65535U
};

static uint16_t cie1931_interp(uint32_t p_q16)
{
    uint32_t idx;
    uint32_t frac;
    uint32_t lo;
    uint32_t hi;

    if (p_q16 == 0U) {
        return 0U;
    }
    if (p_q16 >= 65535U) {
        return 65535U;
    }
    idx = p_q16 >> 11;
    frac = p_q16 & 0x7FFU;
    lo = s_cie1931_lut[idx];
    hi = s_cie1931_lut[idx + 1U];
    return (uint16_t)(lo + (((hi - lo) * frac + 1024U) >> 11));
}

typedef enum {
    WS2812B_STATE_BREATH_IN,
    WS2812B_STATE_BREATH_OUT,
    WS2812B_STATE_OFF,
    WS2812B_STATE_COLOR_CHANGE
} WS2812B_LedState_t;

static uint8_t s_spi_frame[WS2812B_FRAME_BYTES];
static uint8_t s_grb[WS2812B_LED_COUNT][3];
static volatile uint8_t s_busy;
static uint8_t s_brightness = WS2812B_DEFAULT_BRIGHTNESS;

/* WS2812 一位 = 0b100 (0) / 0b110 (1)，一个字节 8 位拼成 24 个 SPI 位 */
static uint32_t encode_byte(uint8_t v)
{
    uint32_t out = 0U;
    uint8_t i;

    for (i = 0U; i < 8U; ++i) {
        out = (out << 3) | (((v & 0x80U) != 0U) ? 0x6U : 0x4U);
        v = (uint8_t)(v << 1);
    }
    return out;
}

static void WS2812B_BuildFrame(void)
{
    uint8_t *p = s_spi_frame;
    uint8_t led;
    uint8_t c;

    for (led = 0U; led < WS2812B_LED_COUNT; ++led) {
        for (c = 0U; c < 3U; ++c) {
            uint32_t v = encode_byte(s_grb[led][c]);
            *p++ = (uint8_t)(v >> 16);
            *p++ = (uint8_t)(v >> 8);
            *p++ = (uint8_t)v;
        }
    }
    for (c = 0U; c < WS2812B_RESET_BYTES; ++c) {
        *p++ = 0U;
    }
}

void WS2812B_Init(void)
{
    uint8_t i;

    bsp_spi2_ws2812_init();
    bsp_dma_spi2_tx_init(s_spi_frame, WS2812B_FRAME_BYTES);

    for (i = 0U; i < WS2812B_LED_COUNT; ++i) {
        s_grb[i][0] = 0U;
        s_grb[i][1] = 0U;
        s_grb[i][2] = 0U;
    }
    s_busy = 0U;
    WS2812B_Update();
}

void WS2812B_SetColor(uint8_t led, uint8_t r, uint8_t g, uint8_t b)
{
    if (led >= WS2812B_LED_COUNT) {
        return;
    }
    /* WS2812B 颜色顺序: GRB */
    s_grb[led][0] = g;
    s_grb[led][1] = r;
    s_grb[led][2] = b;
}

void WS2812B_Update(void)
{
    /* 只启动 DMA 并返回，完成由 DMA1_CH5 中断清 busy */
    if (s_busy != 0U) {
        return;
    }
    WS2812B_BuildFrame();
    s_busy = 1U;
    bsp_spi2_ws2812_start(s_spi_frame, WS2812B_FRAME_BYTES);
}

void WS2812B_SetBrightness(uint8_t brightness)
{
    s_brightness = brightness;
}

uint8_t WS2812B_GetBrightness(void)
{
    return s_brightness;
}

static uint32_t dither_quant_q8(uint32_t q8)
{
    if (q8 == 0U) {
        return 0U;
    }
    /* 0..1 PWM 之间量化到 1/4 级（0, 64, 128, 192, 256），
       保证 333 Hz 刷新下最低脉冲频率 ≥ 83 Hz，避免低频肉眼闪烁 */
    if (q8 < 256U) {
        return ((q8 + 32U) >> 6) << 6;
    }
    return (q8 > 65280U) ? 65280U : q8;
}

static uint8_t dither_step(uint32_t target_q8, uint16_t *err)
{
    uint32_t acc;
    uint32_t out;

    if (target_q8 == 0U) {
        *err = 0U;
        return 0U;
    }
    acc = target_q8 + (uint32_t)(*err);
    out = acc >> 8;
    if (out > 255U) {
        out = 255U;
        *err = 0U;
    } else {
        *err = (uint16_t)(acc & 0xFFU);
    }
    return (uint8_t)out;
}

void WS2812B_Rainbow(void)
{
    static WS2812B_LedState_t state = WS2812B_STATE_BREATH_IN;
    static uint16_t brightness_step;
    static uint16_t off_step;
    static uint16_t hue;
    static uint8_t hue_div;
    static uint32_t next_frame_ms;
    /* 4 颗灯独立一阶 Sigma-Delta 误差累加器，初始相位错开 0/64/128/192，
       让极低亮度下的子级脉冲在空间与时间上共同均匀化 */
    static uint16_t s_err[WS2812B_LED_COUNT][3] = {
        {0U, 0U, 0U},
        {64U, 64U, 64U},
        {128U, 128U, 128U},
        {192U, 192U, 192U}
    };

    uint32_t now = bsp_millis();
    uint8_t max_brightness = s_brightness;
    uint16_t env_step = 0U;
    uint8_t r0 = 0U;
    uint8_t g0 = 0U;
    uint8_t b0 = 0U;
    uint32_t r_q8 = 0U;
    uint32_t g_q8 = 0U;
    uint32_t b_q8 = 0U;
    uint8_t sector;
    uint8_t rem;

    if ((int32_t)(now - next_frame_ms) < 0) {
        return;
    }

    if (max_brightness == 0U) {
        for (uint8_t i = 0U; i < WS2812B_LED_COUNT; ++i) {
            WS2812B_SetColor(i, 0U, 0U, 0U);
        }
        WS2812B_Update();
        next_frame_ms = now + WS2812B_BREATH_FRAME_MS;
        return;
    }

    switch (state) {
    case WS2812B_STATE_BREATH_IN:
        env_step = brightness_step;
        brightness_step++;
        if (brightness_step >= WS2812B_BREATH_HALF_STEPS) {
            brightness_step = 0U;
            state = WS2812B_STATE_BREATH_OUT;
        }
        break;

    case WS2812B_STATE_BREATH_OUT:
        env_step = (uint16_t)(WS2812B_BREATH_HALF_STEPS - brightness_step);
        brightness_step++;
        if (brightness_step >= WS2812B_BREATH_HALF_STEPS) {
            brightness_step = 0U;
            state = WS2812B_STATE_OFF;
        }
        break;

    case WS2812B_STATE_OFF:
        env_step = 0U;
        off_step++;
        if (off_step >= WS2812B_OFF_HOLD_FRAMES) {
            off_step = 0U;
            state = WS2812B_STATE_COLOR_CHANGE;
        }
        break;

    case WS2812B_STATE_COLOR_CHANGE:
    default:
        env_step = 0U;
        hue = (uint16_t)((hue + 24U) % WS2812B_HUE_MAX);
        state = WS2812B_STATE_BREATH_IN;
        break;
    }

    /* 呼吸期间缓慢连续推进色相（约 42 ms 进 1 步，全色环 ~64 s） */
    if (env_step != 0U) {
        if (++hue_div >= 14U) {
            hue_div = 0U;
            hue = (uint16_t)((hue + 1U) % WS2812B_HUE_MAX);
        }
    }

    /* 先在 0..255 满幅计算纯色 HSV→RGB */
    sector = (uint8_t)(hue >> 8);
    rem = (uint8_t)(hue & 0xFFU);

    switch (sector) {
    case 0:  /* 红→黄 */
        r0 = 255U;
        g0 = rem;
        b0 = 0U;
        break;
    case 1:  /* 黄→绿 */
        r0 = (uint8_t)(255U - rem);
        g0 = 255U;
        b0 = 0U;
        break;
    case 2:  /* 绿→青 */
        r0 = 0U;
        g0 = 255U;
        b0 = rem;
        break;
    case 3:  /* 青→蓝 */
        r0 = 0U;
        g0 = (uint8_t)(255U - rem);
        b0 = 255U;
        break;
    case 4:  /* 蓝→紫 */
        r0 = rem;
        g0 = 0U;
        b0 = 255U;
        break;
    case 5:  /* 紫→红 */
    default:
        r0 = 255U;
        g0 = 0U;
        b0 = (uint8_t)(255U - rem);
        break;
    }

    if (env_step != 0U) {
        /* 分两步计算防止 32 位乘法溢出 */
        uint32_t env_q16 = ((uint32_t)env_step * 65535UL + (WS2812B_BREATH_HALF_STEPS / 2U)) /
                           (uint32_t)WS2812B_BREATH_HALF_STEPS;
        uint32_t p_q16 = ((uint32_t)max_brightness * env_q16 + 127UL) / 255UL;
        uint32_t lin16 = cie1931_interp(p_q16);

        if ((lin16 < 64U) && (p_q16 >= 257U)) {
            lin16 = 64U;
        }
        if (lin16 != 0U) {
            uint32_t scale = lin16 + 1U;
            r_q8 = dither_quant_q8(((uint32_t)r0 * scale) >> 8);
            g_q8 = dither_quant_q8(((uint32_t)g0 * scale) >> 8);
            b_q8 = dither_quant_q8(((uint32_t)b0 * scale) >> 8);
        }
    }

    for (uint8_t i = 0U; i < WS2812B_LED_COUNT; ++i) {
        uint8_t r = dither_step(r_q8, &s_err[i][0]);
        uint8_t g = dither_step(g_q8, &s_err[i][1]);
        uint8_t b = dither_step(b_q8, &s_err[i][2]);
        WS2812B_SetColor(i, r, g, b);
    }

    WS2812B_Update();
    next_frame_ms = now + WS2812B_BREATH_FRAME_MS;
}

void DMA1_Channel5_IRQHandler(void) __attribute__((interrupt("WCH-Interrupt-fast")));
void DMA1_Channel5_IRQHandler(void)
{
    if (DMA_GetITStatus(DMA1_IT_TC5) != RESET) {
        DMA_ClearITPendingBit(DMA1_IT_TC5);
        DMA_Cmd(DMA1_Channel5, DISABLE);
        s_busy = 0U;
    }
    if (DMA_GetITStatus(DMA1_IT_TE5) != RESET) {
        DMA_ClearITPendingBit(DMA1_IT_TE5);
        DMA_Cmd(DMA1_Channel5, DISABLE);
        s_busy = 0U;
    }
}
