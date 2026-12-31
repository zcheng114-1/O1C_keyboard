#include "display.h"
#include <stdio.h>
#include <string.h>
#include "board.h"
#include "bsp_clock.h"
#include "bsp_iic.h"
#include "ch32v30x_gpio.h"
#include "ch32v30x_rcc.h"

#define OLED_WIDTH        128U
#define OLED_PAGES          4U
#define OLED_BUF_SIZE      (OLED_WIDTH * OLED_PAGES)
#define OLED_TX_MAX        (OLED_WIDTH + 1U)
#define OLED_CTRL_CMD       0x00U
#define OLED_CTRL_DATA      0x40U
#define OLED_HEIGHT        (OLED_PAGES * 8U)

/* 启动界面布局：左上角状态行 + 中间文字 + 底部进度条 */
#define OLED_BAR_X          4U
#define OLED_BAR_Y         27U
#define OLED_BAR_W        120U
#define OLED_BAR_H          4U

typedef enum {
    OLED_FLUSH_IDLE = 0,
    OLED_FLUSH_START_PAGE,
    OLED_FLUSH_CMD,
    OLED_FLUSH_DATA_START,
    OLED_FLUSH_DATA
} oled_flush_state_t;

static uint8_t s_oled_buf[OLED_BUF_SIZE];
static uint8_t s_oled_tx[OLED_TX_MAX];
static uint8_t s_oled_addr = BOARD_OLED_IIC_ADDR;
/* 影子缓存：记录屏幕上已显示的内容，用于局部刷新 */
static uint8_t s_oled_shadow[OLED_BUF_SIZE];
static uint8_t s_oled_need_full = 1U;
static uint8_t s_oled_dirty_pending;
static uint8_t s_oled_screen_off;
static oled_flush_state_t s_oled_flush_state = OLED_FLUSH_IDLE;
static uint8_t s_oled_cur_page;
static uint16_t s_oled_cur_first;
static uint16_t s_oled_cur_last;

/* 8x8 点阵字库：每字符 7 行，bit7 为最左像素 */
typedef struct {
    char ch;
    uint8_t rows[7];
} oled_glyph_t;

static const oled_glyph_t s_oled_font[] = {
    {' ',  {0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00}},
    {'!',  {0x18, 0x18, 0x18, 0x18, 0x18, 0x00, 0x18}},
    {'%',  {0x62, 0x64, 0x08, 0x10, 0x26, 0x46, 0x00}},
    {'-',  {0x00, 0x00, 0x00, 0x7E, 0x00, 0x00, 0x00}},
    {'.',  {0x00, 0x00, 0x00, 0x00, 0x00, 0x18, 0x18}},
    {'/',  {0x02, 0x06, 0x0C, 0x18, 0x30, 0x60, 0x40}},
    {'0',  {0x3C, 0x66, 0x6E, 0x76, 0x66, 0x66, 0x3C}},
    {'1',  {0x18, 0x38, 0x18, 0x18, 0x18, 0x18, 0x7E}},
    {'2',  {0x3C, 0x66, 0x06, 0x0C, 0x18, 0x30, 0x7E}},
    {'3',  {0x3C, 0x66, 0x06, 0x1C, 0x06, 0x66, 0x3C}},
    {'4',  {0x0C, 0x1C, 0x3C, 0x6C, 0x7E, 0x0C, 0x0C}},
    {'5',  {0x7E, 0x60, 0x7C, 0x06, 0x06, 0x66, 0x3C}},
    {'6',  {0x3C, 0x66, 0x60, 0x7C, 0x66, 0x66, 0x3C}},
    {'7',  {0x7E, 0x66, 0x0C, 0x18, 0x18, 0x18, 0x18}},
    {'8',  {0x3C, 0x66, 0x66, 0x3C, 0x66, 0x66, 0x3C}},
    {'9',  {0x3C, 0x66, 0x66, 0x3E, 0x06, 0x66, 0x3C}},
    {':',  {0x00, 0x18, 0x18, 0x00, 0x18, 0x18, 0x00}},
    {'>',  {0x30, 0x18, 0x0C, 0x06, 0x0C, 0x18, 0x30}},
    {'A',  {0x18, 0x3C, 0x66, 0x66, 0x7E, 0x66, 0x66}},
    {'B',  {0x7C, 0x66, 0x66, 0x7C, 0x66, 0x66, 0x7C}},
    {'C',  {0x3C, 0x66, 0x60, 0x60, 0x60, 0x66, 0x3C}},
    {'D',  {0x78, 0x6C, 0x66, 0x66, 0x66, 0x6C, 0x78}},
    {'E',  {0x7E, 0x60, 0x60, 0x78, 0x60, 0x60, 0x7E}},
    {'F',  {0x7E, 0x60, 0x60, 0x78, 0x60, 0x60, 0x60}},
    {'G',  {0x3C, 0x66, 0x60, 0x6E, 0x66, 0x66, 0x3C}},
    {'H',  {0x66, 0x66, 0x66, 0x7E, 0x66, 0x66, 0x66}},
    {'I',  {0x3C, 0x18, 0x18, 0x18, 0x18, 0x18, 0x3C}},
    {'J',  {0x1E, 0x0C, 0x0C, 0x0C, 0x6C, 0x6C, 0x38}},
    {'K',  {0x66, 0x6C, 0x78, 0x70, 0x78, 0x6C, 0x66}},
    {'L',  {0x60, 0x60, 0x60, 0x60, 0x60, 0x60, 0x7E}},
    {'M',  {0x63, 0x77, 0x7F, 0x6B, 0x63, 0x63, 0x63}},
    {'N',  {0x66, 0x76, 0x7E, 0x7E, 0x6E, 0x66, 0x66}},
    {'O',  {0x3C, 0x66, 0x66, 0x66, 0x66, 0x66, 0x3C}},
    {'P',  {0x7C, 0x66, 0x66, 0x7C, 0x60, 0x60, 0x60}},
    {'Q',  {0x3C, 0x66, 0x66, 0x66, 0x6E, 0x3C, 0x0E}},
    {'R',  {0x7C, 0x66, 0x66, 0x7C, 0x6C, 0x66, 0x66}},
    {'S',  {0x3C, 0x66, 0x60, 0x3C, 0x06, 0x66, 0x3C}},
    {'T',  {0x7E, 0x18, 0x18, 0x18, 0x18, 0x18, 0x18}},
    {'U',  {0x66, 0x66, 0x66, 0x66, 0x66, 0x66, 0x3C}},
    {'V',  {0x66, 0x66, 0x66, 0x66, 0x66, 0x3C, 0x18}},
    {'W',  {0x63, 0x63, 0x63, 0x6B, 0x7F, 0x77, 0x63}},
    {'X',  {0x66, 0x66, 0x3C, 0x18, 0x3C, 0x66, 0x66}},
    {'Y',  {0x66, 0x66, 0x66, 0x3C, 0x18, 0x18, 0x18}},
    {'Z',  {0x7E, 0x06, 0x0C, 0x18, 0x30, 0x60, 0x7E}},
    {'a',  {0x00, 0x00, 0x3C, 0x06, 0x3E, 0x66, 0x3E}},
    {'b',  {0x60, 0x60, 0x7C, 0x66, 0x66, 0x66, 0x7C}},
    {'e',  {0x00, 0x00, 0x3C, 0x66, 0x7E, 0x60, 0x3C}},
    {'g',  {0x00, 0x00, 0x3E, 0x66, 0x3E, 0x06, 0x3C}},
    {'i',  {0x18, 0x00, 0x38, 0x18, 0x18, 0x18, 0x3C}},
    {'m',  {0x00, 0x00, 0x76, 0x7F, 0x6B, 0x63, 0x63}},
    {'n',  {0x00, 0x00, 0x6C, 0x76, 0x66, 0x66, 0x66}},
    {'o',  {0x00, 0x00, 0x3C, 0x66, 0x66, 0x66, 0x3C}},
    {'s',  {0x00, 0x00, 0x3E, 0x60, 0x3C, 0x06, 0x7C}},
    {'t',  {0x18, 0x18, 0x7E, 0x18, 0x18, 0x18, 0x0E}},
};

static const uint8_t s_oled_blank_glyph[7] = {0};

static void oled_clear(void)
{
    memset(s_oled_buf, 0x00, sizeof(s_oled_buf));
}

static void oled_pixel(uint16_t x, uint16_t y, uint8_t on)
{
    uint8_t mask;

    if ((x >= OLED_WIDTH) || (y >= OLED_HEIGHT)) {
        return;
    }

    mask = (uint8_t)(1U << (y & 7U));
    if (on != 0U) {
        s_oled_buf[(y >> 3) * OLED_WIDTH + x] |= mask;
    } else {
        s_oled_buf[(y >> 3) * OLED_WIDTH + x] &= (uint8_t)~mask;
    }
}

static void oled_rect(uint16_t x0, uint16_t y0, uint16_t w, uint16_t h, uint8_t on)
{
    uint16_t x;
    uint16_t y;

    for (y = 0U; y < h; y++) {
        for (x = 0U; x < w; x++) {
            oled_pixel((uint16_t)(x0 + x), (uint16_t)(y0 + y), on);
        }
    }
}

static const uint8_t *oled_glyph(char c)
{
    uint8_t i;

    for (i = 0U; i < (uint8_t)(sizeof(s_oled_font) / sizeof(s_oled_font[0])); i++) {
        if (s_oled_font[i].ch == c) {
            return s_oled_font[i].rows;
        }
    }

    return s_oled_blank_glyph;
}

static void oled_draw_char(uint8_t x, uint8_t y, uint8_t scale, char c)
{
    const uint8_t *rows = oled_glyph(c);
    uint8_t row;
    uint8_t col;
    uint8_t sx;
    uint8_t sy;

    for (row = 0U; row < 7U; row++) {
        for (col = 0U; col < 7U; col++) {
            if ((rows[row] & (uint8_t)(0x80U >> col)) == 0U) {
                continue;
            }
            for (sy = 0U; sy < scale; sy++) {
                for (sx = 0U; sx < scale; sx++) {
                    oled_pixel((uint16_t)(x + (col * scale) + sx),
                               (uint16_t)(y + (row * scale) + sy), 1U);
                }
            }
        }
    }
}

static void oled_draw_text(uint8_t x, uint8_t y, uint8_t scale, const char *text)
{
    while (*text != '\0') {
        oled_draw_char(x, y, scale, *text);
        x = (uint8_t)(x + (8U * scale));
        text++;
    }
}

static void oled_draw_text_center(const char *text)
{
    uint16_t len = (uint16_t)strlen(text);
    uint16_t width = (uint16_t)(len * 16U);
    uint8_t scale = 2U;
    uint8_t y;

    if (width > OLED_WIDTH) {
        scale = 1U;
        width = (uint16_t)(len * 8U);
    }

    y = (uint8_t)((OLED_HEIGHT - (7U * scale)) / 2U);
    oled_draw_text((uint8_t)((OLED_WIDTH - width) / 2U), y, scale, text);
}

static void oled_draw_text_center_at(uint8_t y, uint8_t scale, const char *text)
{
    uint16_t width = (uint16_t)(strlen(text) * 8U * scale);

    if (width > OLED_WIDTH) {
        width = OLED_WIDTH;
    }
    oled_draw_text((uint8_t)((OLED_WIDTH - width) / 2U), y, scale, text);
}

static void oled_clear_bar(void)
{
    oled_rect(OLED_BAR_X, OLED_BAR_Y, OLED_BAR_W, OLED_BAR_H, 0U);
}

static void oled_draw_bar(uint8_t step, uint8_t total)
{
    uint16_t filled;

    if (total == 0U) {
        return;
    }

    filled = (uint16_t)(((uint16_t)step * OLED_BAR_W) / total);
    oled_rect(OLED_BAR_X, OLED_BAR_Y, filled, OLED_BAR_H, 1U);
}

static uint8_t oled_send(uint8_t control, const uint8_t *payload, uint16_t len)
{
    if (len > (OLED_TX_MAX - 1U)) {
        return 3U;
    }

    s_oled_tx[0] = control;
    memcpy(&s_oled_tx[1], payload, len);

    return bsp_iic_write(s_oled_addr, s_oled_tx, (uint16_t)(len + 1U));
}

/* 同步整屏/脏区刷新（仅用于上电初始化、启动动画与熄屏清屏） */
static void display_flush_sync(void)
{
    uint8_t page;

    bsp_iic_wait_idle(50U);
    s_oled_flush_state = OLED_FLUSH_IDLE;
    s_oled_dirty_pending = 0U;

    for (page = 0U; page < OLED_PAGES; page++) {
        const uint8_t *cur = &s_oled_buf[page * OLED_WIDTH];
        uint8_t *shadow = &s_oled_shadow[page * OLED_WIDTH];
        uint8_t addr_cmds[3];
        uint16_t first = 0U;
        uint16_t last = (uint16_t)(OLED_WIDTH - 1U);
        uint16_t i;

        if (s_oled_need_full == 0U) {
            uint8_t dirty = 0U;

            for (i = 0U; i < OLED_WIDTH; i++) {
                if (cur[i] != shadow[i]) {
                    if (dirty == 0U) {
                        first = i;
                        dirty = 1U;
                    }
                    last = i;
                }
            }
            if (dirty == 0U) {
                continue;
            }
        }

        addr_cmds[0] = (uint8_t)(0xB0U + page);
        addr_cmds[1] = (uint8_t)(first & 0x0FU);
        addr_cmds[2] = (uint8_t)(0x10U | (first >> 4));

        if (oled_send(OLED_CTRL_CMD, addr_cmds, 3U) != 0U) {
            s_oled_need_full = 1U;
            return;
        }
        if (oled_send(OLED_CTRL_DATA, &cur[first],
                      (uint16_t)(last - first + 1U)) != 0U) {
            s_oled_need_full = 1U;
            return;
        }

        memcpy(&shadow[first], &cur[first], (size_t)(last - first + 1U));
    }

    s_oled_need_full = 0U;
}

static uint8_t oled_find_dirty_span(uint8_t page, uint16_t *out_first, uint16_t *out_last)
{
    const uint8_t *cur = &s_oled_buf[page * OLED_WIDTH];
    const uint8_t *shadow = &s_oled_shadow[page * OLED_WIDTH];
    uint16_t first = 0U;
    uint16_t last = (uint16_t)(OLED_WIDTH - 1U);
    uint16_t i;

    if (s_oled_need_full != 0U) {
        *out_first = 0U;
        *out_last = (uint16_t)(OLED_WIDTH - 1U);
        return 1U;
    }

    {
        uint8_t dirty = 0U;

        for (i = 0U; i < OLED_WIDTH; i++) {
            if (cur[i] != shadow[i]) {
                if (dirty == 0U) {
                    first = i;
                    dirty = 1U;
                }
                last = i;
            }
        }
        if (dirty == 0U) {
            return 0U;
        }
    }

    *out_first = first;
    *out_last = last;
    return 1U;
}

/* 推进非阻塞页刷状态机：零忙等，可在主循环高频调用 */
static void display_poll(void)
{
    bsp_iic_poll();

    if ((s_oled_flush_state == OLED_FLUSH_CMD) || (s_oled_flush_state == OLED_FLUSH_DATA)) {
        uint8_t err;

        if (bsp_iic_is_busy() != 0U) {
            return;
        }
        err = bsp_iic_take_error();
        if (err != 0U) {
            s_oled_need_full = 1U;
            s_oled_flush_state = OLED_FLUSH_IDLE;
            return;
        }

        if (s_oled_flush_state == OLED_FLUSH_CMD) {
            s_oled_flush_state = OLED_FLUSH_DATA_START;
        } else {
            /* 使用实际通过 DMA 发出的 s_oled_tx[1..] 同步影子缓存，避免并发改缓冲导致撕裂 */
            uint16_t len = (uint16_t)(s_oled_cur_last - s_oled_cur_first + 1U);

            memcpy(&s_oled_shadow[s_oled_cur_page * OLED_WIDTH + s_oled_cur_first],
                   &s_oled_tx[1], len);
            s_oled_cur_page++;
            if (s_oled_cur_page < OLED_PAGES) {
                s_oled_flush_state = OLED_FLUSH_START_PAGE;
            } else {
                s_oled_need_full = 0U;
                s_oled_flush_state = OLED_FLUSH_IDLE;
            }
        }
    }

    if (s_oled_flush_state == OLED_FLUSH_IDLE) {
        if ((s_oled_dirty_pending == 0U) || (s_oled_screen_off != 0U)) {
            return;
        }
        s_oled_dirty_pending = 0U;
        s_oled_cur_page = 0U;
        s_oled_flush_state = OLED_FLUSH_START_PAGE;
    }

    if (s_oled_flush_state == OLED_FLUSH_START_PAGE) {
        uint16_t first = 0U;
        uint16_t last = 0U;
        uint8_t rc;

        while (s_oled_cur_page < OLED_PAGES) {
            if (oled_find_dirty_span(s_oled_cur_page, &first, &last) != 0U) {
                break;
            }
            s_oled_cur_page++;
        }
        if (s_oled_cur_page >= OLED_PAGES) {
            s_oled_need_full = 0U;
            s_oled_flush_state = OLED_FLUSH_IDLE;
            return;
        }

        s_oled_cur_first = first;
        s_oled_cur_last = last;
        s_oled_tx[0] = OLED_CTRL_CMD;
        s_oled_tx[1] = (uint8_t)(0xB0U + s_oled_cur_page);
        s_oled_tx[2] = (uint8_t)(first & 0x0FU);
        s_oled_tx[3] = (uint8_t)(0x10U | (first >> 4));

        rc = bsp_iic_write_async(s_oled_addr, s_oled_tx, 4U);
        if (rc == 0U) {
            s_oled_flush_state = OLED_FLUSH_CMD;
        } else if (rc == 3U) {
            /* 上一次 STOP 仍在总线上收尾，下一轮主循环重试 */
            return;
        } else {
            s_oled_need_full = 1U;
            s_oled_flush_state = OLED_FLUSH_IDLE;
        }
        return;
    }

    if (s_oled_flush_state == OLED_FLUSH_DATA_START) {
        uint16_t len = (uint16_t)(s_oled_cur_last - s_oled_cur_first + 1U);
        uint8_t rc;

        s_oled_tx[0] = OLED_CTRL_DATA;
        memcpy(&s_oled_tx[1],
               &s_oled_buf[s_oled_cur_page * OLED_WIDTH + s_oled_cur_first], len);

        rc = bsp_iic_write_async(s_oled_addr, s_oled_tx, (uint16_t)(len + 1U));
        if (rc == 0U) {
            s_oled_flush_state = OLED_FLUSH_DATA;
        } else if (rc == 3U) {
            return;
        } else {
            s_oled_need_full = 1U;
            s_oled_flush_state = OLED_FLUSH_IDLE;
        }
    }
}

static uint8_t oled_probe(void)
{
    /* 只发地址不跟数据，收到 ACK 即认为从机存在 */
    return bsp_iic_write(s_oled_addr, NULL, 0U);
}

static uint8_t oled_select_address(void)
{
    static const uint8_t candidates[2] = {0x78U, 0x7AU};
    uint8_t i;

    for (i = 0U; i < 2U; i++) {
        uint8_t ack;

        s_oled_addr = candidates[i];
        ack = oled_probe();
        if (ack == 0U) {
            return 0U;
        }
    }

    s_oled_addr = BOARD_OLED_IIC_ADDR;
    return 1U;
}

static void oled_boot_status(void)
{
    oled_rect(0U, 0U, OLED_WIDTH, 8U, 0U);
    oled_draw_text(0U, 0U, 1U, "Booting...");
}

/* SSD1306 复位：RES(PB12) 拉低 20 ms 后再拉高，等待面板内部稳定 */
static void oled_reset(void)
{
    GPIO_InitTypeDef gpio;

    RCC_APB2PeriphClockCmd(RCC_APB2Periph_GPIOB, ENABLE);

    gpio.GPIO_Pin = BOARD_OLED_RES_PIN;
    gpio.GPIO_Speed = GPIO_Speed_50MHz;
    gpio.GPIO_Mode = GPIO_Mode_Out_PP;
    GPIO_Init(BOARD_OLED_RES_PORT, &gpio);

    GPIO_ResetBits(BOARD_OLED_RES_PORT, BOARD_OLED_RES_PIN);
    bsp_delay_ms(20U);
    GPIO_SetBits(BOARD_OLED_RES_PORT, BOARD_OLED_RES_PIN);
    bsp_delay_ms(100U);
}

void display_init(void)
{
    static const uint8_t init_cmds[] = {
        0xAEU,              /* display off */
        0xD5U, 0x80U,       /* clock divide / osc freq */
        0xA8U, 0x1FU,       /* multiplex ratio: 32 行 */
        0xD3U, 0x00U,       /* display offset */
        0x40U,              /* start line 0 */
        0x8DU, 0x14U,       /* charge pump on */
        0x20U, 0x02U,       /* page addressing：局部刷新使用页/列定位命令 */
        0xA1U,              /* segment remap */
        0xC8U,              /* COM scan remap */
        0xDAU, 0x02U,       /* COM pins: 128x32 配置 */
        0x81U, 0x8FU,       /* contrast */
        0xD9U, 0xF1U,       /* pre-charge period */
        0xDBU, 0x40U,       /* VCOMH deselect level */
        0xA4U,              /* display follows RAM */
        0xA6U,              /* normal (not inverted) */
        0x2EU,              /* scroll off */
        0xAFU               /* display on */
    };

    oled_reset();
    bsp_iic_init();
    bsp_delay_ms(100U);

    if (oled_select_address() != 0U) {
        /* 400 kHz 无应答时降到 100 kHz 重试 */
        bsp_iic_set_speed(100000U);
        bsp_delay_ms(10U);
        (void)oled_select_address();
    }

    (void)oled_send(OLED_CTRL_CMD, init_cmds, (uint16_t)sizeof(init_cmds));

    oled_clear();
    s_oled_need_full = 1U;
    s_oled_screen_off = 0U;
    s_oled_dirty_pending = 0U;
    s_oled_flush_state = OLED_FLUSH_IDLE;
    display_flush_sync();
}

void display_boot_begin(void)
{
    uint8_t step;

    oled_clear();
    oled_boot_status();
    display_flush_sync();

    /* 启动动画：进度条从左向右扫过一遍 */
    for (step = 1U; step <= 8U; step++) {
        oled_draw_bar(step, 8U);
        display_flush_sync();
        bsp_delay_ms(20U);
    }

    oled_clear_bar();
    display_flush_sync();
}

void display_boot_step(uint8_t step, uint8_t total, const char *name)
{
    oled_rect(0U, 8U, OLED_WIDTH, 16U, 0U);
    oled_draw_text_center(name);
    oled_clear_bar();
    oled_draw_bar(step, total);
    display_flush_sync();
}

void display_main_screen(void)
{
    oled_clear();
    oled_draw_text_center("O1C");
    display_flush();
}

void display_menu_screen(uint8_t selected, const char *const *items, uint8_t count)
{
    uint8_t i;
    uint8_t visible = (count > 3U) ? 3U : count;
    uint8_t first = 0U;

    /* 超过 3 项时滚动显示，保持当前选项可见 */
    if (count > 3U) {
        if (selected > 2U) {
            first = (uint8_t)(selected - 2U);
        }
        if ((uint16_t)first + visible > count) {
            first = (uint8_t)(count - visible);
        }
    }

    oled_clear();
    oled_draw_text(0U, 0U, 1U, "CONFIG");

    for (i = 0U; i < visible; i++) {
        uint8_t idx = (uint8_t)(first + i);
        uint8_t y = (uint8_t)(9U + (i * 8U));

        oled_draw_text(0U, y, 1U, (idx == selected) ? ">" : " ");
        oled_draw_text(8U, y, 1U, items[idx]);
    }

    display_flush();
}

void display_brightness_screen(uint8_t value)
{
    char text[6];

    snprintf(text, sizeof(text), "%u", (unsigned)value);

    oled_clear();
    oled_draw_text_center_at(0U, 1U, "RGB BRIGHT");
    oled_draw_text_center_at(9U, 2U, text);
    oled_draw_text_center_at(24U, 1U, "PRESS TO SET");
    display_flush();
}

void display_rate_screen(uint16_t rate_hz)
{
    oled_clear();
    oled_draw_text_center_at(0U, 1U, "RATE");
    oled_draw_text_center_at(9U, 2U, (rate_hz >= 8000U) ? "8K" : "1K");
    oled_draw_text_center_at(24U, 1U, "PRESS TO SET");
    display_flush();
}

void display_rt_screen(uint8_t enabled, uint8_t field, const uint16_t *sens_steps)
{
    char line[20];

    oled_clear();
    oled_draw_text(0U, 0U, 1U, "RT SETTING");

    if (field == 0U) {
        oled_draw_text(0U, 9U, 1U, ">");
        oled_draw_text(8U, 9U, 1U, (enabled != 0U) ? "ON" : "OFF");
    } else {
        uint16_t steps = sens_steps[field - 1U];

        snprintf(line, sizeof(line), ">CH%u %u.%uMM", (unsigned)field,
                 (unsigned)(steps / 10U), (unsigned)(steps % 10U));
        oled_draw_text(0U, 9U, 1U, line);
    }

    oled_draw_text(0U, 17U, 1U, "TURN TO SET");
    oled_draw_text(0U, 25U, 1U, "PRESS OK");
    display_flush();
}

void display_cal_screen(uint8_t channel, const char *status, uint8_t active,
                        uint16_t height_mm10, const uint8_t *curve)
{
    char line[16];
    uint8_t i;
    uint8_t prev_y = 0U;

    oled_clear();

    snprintf(line, sizeof(line), "CAL CH%u", (unsigned)(channel + 1U));
    oled_draw_text(0U, 0U, 1U, line);
    oled_draw_text(0U, 9U, 1U, status);

    snprintf(line, sizeof(line), "%u.%uMM", (unsigned)(height_mm10 / 10U),
             (unsigned)(height_mm10 % 10U));
    oled_draw_text(0U, 17U, 1U, line);

    oled_draw_text(0U, 25U, 1U, (active != 0U) ? "BTN STOP" : "PRESS GO");

    /* 右侧 64 列实时曲线：纵坐标为高度（0 在底部），横坐标为时间 */
    for (i = 0U; i < DISPLAY_CAL_CURVE_POINTS; i++) {
        uint8_t x = (uint8_t)(64U + i);
        uint8_t y = curve[i];
        uint8_t y0 = (i == 0U) ? y : prev_y;
        uint8_t yy;

        if (y0 <= y) {
            for (yy = y0; yy <= y; yy++) oled_pixel(x, yy, 1U);
        } else {
            for (yy = y; yy <= y0; yy++) oled_pixel(x, yy, 1U);
        }
        prev_y = y;
    }

    display_flush();
}

void display_cal_exit_screen(uint8_t keep)
{
    oled_clear();
    oled_draw_text(0U, 0U, 1U, "CAL END");
    oled_draw_text(0U, 9U, 1U, ">");
    oled_draw_text(8U, 9U, 1U, (keep != 0U) ? "KEEP" : "DISCARD");
    oled_draw_text(0U, 17U, 1U, "TURN TO SET");
    oled_draw_text(0U, 25U, 1U, "PRESS OK");
    display_flush();
}

void display_media_screen(uint8_t idx, uint8_t count, const char *label,
                          uint8_t play_on, uint8_t bad)
{
    char line[20];

    oled_clear();
    if (count == 0U) {
        oled_draw_text(0U, 0U, 1U, "MEDIA");
        oled_draw_text(0U, 9U, 1U, "NO MEDIA");
        oled_draw_text(0U, 17U, 1U, "UPLOAD VIA PC");
        oled_draw_text(0U, 25U, 1U, "HOLD EXIT");
        display_flush();
        return;
    }

    snprintf(line, sizeof(line), "MEDIA %u/%u",
             (unsigned)(idx + 1U), (unsigned)count);
    oled_draw_text(0U, 0U, 1U, line);

    if (bad != 0U) {
        oled_draw_text(0U, 9U, 1U, ">BAD");
    } else {
        char name[10];
        uint8_t i;

        for (i = 0U; i < 8U && label[i] != '\0'; i++) {
            char c = label[i];
            if (c >= 'a' && c <= 'z') c = (char)(c - ('a' - 'A'));
            name[i] = c;
        }
        name[i] = '\0';
        snprintf(line, sizeof(line), ">%s", (i != 0U) ? name : "ASSET");
        oled_draw_text(0U, 9U, 1U, line);
    }

    oled_draw_text(0U, 17U, 1U, (play_on != 0U) ? "PLAY ON" : "PLAY OFF");
    oled_draw_text(0U, 25U, 1U, (play_on != 0U) ? "PRESS STOP" : "PRESS PLAY");
    display_flush();
}

#ifdef DEBUG_OLED_ADC_VIEW
void display_adc_debug_screen(const uint16_t adc_raw[4], const uint16_t mv[4])
{
    char line[20];
    uint8_t i;

    oled_clear();
    for (i = 0U; i < 4U; i++) {
        uint16_t v = mv[i];
        snprintf(line, sizeof(line), "CH%u:%4u %u.%03uV",
                 (unsigned)(i + 1U),
                 (unsigned)adc_raw[i],
                 (unsigned)(v / 1000U),
                 (unsigned)(v % 1000U));
        oled_draw_text(0U, (uint8_t)(i * 8U), 1U, line);
    }
    display_flush();
}
#endif

void display_boot_done(void)
{
    display_main_screen();
}

void display_task(void)
{
    static uint32_t last_flush;

    display_poll();

    if ((s_oled_flush_state == OLED_FLUSH_IDLE) &&
        (s_oled_screen_off == 0U) &&
        ((uint32_t)(bsp_millis() - last_flush) >= 1000U)) {
        last_flush = bsp_millis();
        display_flush();
    }
}

void display_flush(void)
{
    if (s_oled_screen_off != 0U) {
        return;
    }
    s_oled_dirty_pending = 1U;
    display_poll();
}

void display_blit_frame(const uint8_t *frame512)
{
    if (frame512 == 0) {
        return;
    }
    memcpy(s_oled_buf, frame512, OLED_BUF_SIZE);
    display_flush();
}

uint8_t display_is_busy(void)
{
    return (s_oled_flush_state != OLED_FLUSH_IDLE) ? 1U : 0U;
}

uint8_t display_has_pending(void)
{
    return s_oled_dirty_pending;
}

void display_screen_off(void)
{
    static const uint8_t off_cmd = 0xAEU;

    s_oled_screen_off = 1U;
    bsp_iic_wait_idle(50U);
    s_oled_flush_state = OLED_FLUSH_IDLE;
    s_oled_dirty_pending = 0U;
    (void)oled_send(OLED_CTRL_CMD, &off_cmd, 1U);
    oled_clear();
    s_oled_need_full = 1U;
    display_flush_sync();
}

void display_screen_on(void)
{
    static const uint8_t on_cmd = 0xAFU;

    bsp_iic_wait_idle(50U);
    s_oled_screen_off = 0U;
    s_oled_need_full = 1U;
    s_oled_dirty_pending = 1U;
    (void)oled_send(OLED_CTRL_CMD, &on_cmd, 1U);
}

void display_force_full(void)
{
    s_oled_need_full = 1U;
}
