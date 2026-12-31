#include "app_scheduler.h"
#include "bsp_adc.h"
#include "bsp_clock.h"
#include "bsp_dma.h"
#include "bsp_gpio.h"
#include "bsp_iwdg.h"
#include "bsp_tim.h"
#include "bsp_uart.h"
#include "bsp_ws2812.h"
#include "display.h"
#include "encoder.h"
#include "fw_update.h"
#include "hid_keyboard_api.h"
#include "key_filter.h"
#include "mag_calib.h"
#include "media_player.h"
#include "media_store.h"
#include "usb_device.h"
#include "board.h"
#include "ch32v30x_gpio.h"
#include "ch32v30x_tim.h"
#include "usbd_comp_kbd_comm.h"
#include "ui_config.h"
#include "user_param_flash.h"

extern void HID_AdcKeys_Init(void);
extern void HID_AdcKeys_Process(void);
extern void app_vendor_out_task(void);

#define APP_BOOT_STEP_COUNT 11U

extern volatile uint32_t g_dbg_kbd_tx;
extern volatile uint32_t g_dbg_kbd_ack;
extern volatile uint8_t g_dbg_kbd_last[8];

#define ENC_KEY_DEBOUNCE_SAMPLES 16U

static uint8_t s_enc_key_stable;
static uint8_t s_enc_key_candidate;
static uint16_t s_enc_key_count;

static volatile uint32_t s_dbg_key_edges;
static volatile uint32_t s_dbg_key_commits;
static volatile uint8_t s_dbg_key_raw;
static uint8_t s_dbg_key_raw_prev = 0xFFU;

static void app_rate_key_init(void)
{
    s_enc_key_stable = 0U;
    s_enc_key_candidate = 0U;
    s_enc_key_count = 0U;

    /* 回报率由参数页 / CONFIG 菜单维护，不再根据上电按键决定 */
    HID_Kbd_SetPhysicalKey(HID_PHYS_ENC_KEY, 0U);
}

static void app_rate_key_task(void)
{
    uint8_t pressed = (GPIO_ReadInputDataBit(BOARD_ENC_KEY_PORT, BOARD_ENC_KEY_PIN) == Bit_RESET) ? 1U : 0U;

    if (pressed != s_dbg_key_raw_prev) {
        s_dbg_key_raw_prev = pressed;
        s_dbg_key_raw = pressed;
        s_dbg_key_edges++;
    }

    if (pressed != s_enc_key_candidate) {
        s_enc_key_candidate = pressed;
        s_enc_key_count = 1U;
    } else if (s_enc_key_count < ENC_KEY_DEBOUNCE_SAMPLES) {
        s_enc_key_count++;
    }

    if ((s_enc_key_count >= ENC_KEY_DEBOUNCE_SAMPLES) &&
        (s_enc_key_stable != s_enc_key_candidate)) {
        s_enc_key_stable = s_enc_key_candidate;
        s_enc_key_count = 0U;
        s_dbg_key_commits++;
        HID_Kbd_SetPhysicalKey(HID_PHYS_ENC_KEY,
                               ((UI_MainActive() != 0U) && (s_enc_key_stable != 0U))
                                   ? Encoder_GetKeyUsage()
                                   : 0U);
        HID_Kbd_RequestSend();
    }
}

void app_init(void)
{
    /* 时钟与 IO 优先，随后立刻点亮屏幕，用屏幕显示后续初始化流程 */
    bsp_clock_init();
    bsp_gpio_init();
    bsp_systick_init();
    display_init();
    display_boot_begin();

    display_boot_step(1U, APP_BOOT_STEP_COUNT, "Init UART");
    bsp_uart1_init(115200U);

    display_boot_step(2U, APP_BOOT_STEP_COUNT, "Init DMA");
    bsp_dma_init();

    display_boot_step(3U, APP_BOOT_STEP_COUNT, "Init TIM");
    bsp_tim2_init();
    bsp_tim3_encoder_init();
    Encoder_Init(&g_encoder, TIM3);

    display_boot_step(4U, APP_BOOT_STEP_COUNT, "Init ADC");
    bsp_adc_init();
    bsp_adc_start();
    bsp_delay_ms(2U);

    display_boot_step(5U, APP_BOOT_STEP_COUNT, "Init LED");
    WS2812B_Init();

    display_boot_step(6U, APP_BOOT_STEP_COUNT, "Init USB");
    usb_device_init();

    display_boot_step(7U, APP_BOOT_STEP_COUNT, "Init KEY");
    HID_AdcKeys_Init();

    /* 参数页覆盖默认阈值 / RT / 键码 / 校准端点（无效则保持默认值） */
    display_boot_step(8U, APP_BOOT_STEP_COUNT, "Init FLASH");
    UserParam_LoadAndApply();

    display_boot_step(9U, APP_BOOT_STEP_COUNT, "Init MAG");
    MagCalib_ApplyRestBaseline();

    display_boot_step(10U, APP_BOOT_STEP_COUNT, "Init IWDG");
    bsp_iwdg_init();

    display_boot_step(11U, APP_BOOT_STEP_COUNT, "Init ENC");
    app_rate_key_init();

    MediaStore_Init();
    FwUpdate_Init();
    MediaPlayer_Init();
    UI_Init();
    display_boot_done();
}

void app_loop(void)
{
    static uint32_t last_edges;
    static uint32_t last_commits;
    static uint32_t last_tx;

    bsp_log("[DBG] key diag start\r\n");

    for (;;) {
        /* Flash 防抖保存 + 磁轴校准 FSM（均需主循环上下文） */
        UserParam_Process();
        MagCalib_Process();

        uint32_t edges = s_dbg_key_edges;
        uint32_t commits = s_dbg_key_commits;
        uint32_t tx = g_dbg_kbd_tx;
        uint32_t ack = g_dbg_kbd_ack;

        if ((edges != last_edges) || (commits != last_commits) || (tx != last_tx)) {
            last_edges = edges;
            last_commits = commits;
            last_tx = tx;
            bsp_log("[K] raw=%u st=%u edge=%lu cmt=%lu tx=%lu ack=%lu last=%02X %02X %02X %02X %02X %02X %02X %02X\r\n",
                    (unsigned)s_dbg_key_raw, (unsigned)s_enc_key_stable,
                    (unsigned long)edges, (unsigned long)commits, (unsigned long)tx,
                    (unsigned long)ack,
                    (unsigned)g_dbg_kbd_last[0], (unsigned)g_dbg_kbd_last[1],
                    (unsigned)g_dbg_kbd_last[2], (unsigned)g_dbg_kbd_last[3],
                    (unsigned)g_dbg_kbd_last[4], (unsigned)g_dbg_kbd_last[5],
                    (unsigned)g_dbg_kbd_last[6], (unsigned)g_dbg_kbd_last[7]);
        }

        app_vendor_out_task();
        MediaStore_Task();
        FwUpdate_Task();
        WS2812B_Rainbow();
#ifdef DEBUG_OLED_ADC_VIEW
        {
            static uint32_t last_adc_ui_ms;
            uint32_t now_ms = bsp_millis();
            if ((display_is_busy() == 0U) && ((uint32_t)(now_ms - last_adc_ui_ms) >= 50U)) {
                uint16_t adc_raw[4];
                uint16_t mv[4];
                uint8_t ch;

                last_adc_ui_ms = now_ms;
                for (ch = 0U; ch < 4U; ch++) {
                    /* 霍尔移至背面后 bsp_adc_get_raw() 已为正向原始 ADC，
                       key_filter_get() 返回中值+EMA 滤波后的实际硬件 ADC 码值 */
                    uint16_t ema = key_filter_get(ch, 0, 0);
                    uint16_t raw_f = (ema <= 4095U) ? ema : 4095U;
                    adc_raw[ch] = raw_f;
                    mv[ch] = (uint16_t)(((uint32_t)raw_f * 3300U + 2047U) / 4095U);
                }
                display_adc_debug_screen(adc_raw, mv);
            }
        }
        display_task();
#else
        MediaPlayer_Task();
        display_task();
        UI_Task();
#endif
        bsp_iwdg_feed();
    }
}

void app_adc_block_isr(const uint16_t *block, uint8_t count)
{
    (void)block;
    (void)count;
    key_filter_tick();
    HID_AdcKeys_Process();
    Encoder_Process(&g_encoder);
    app_rate_key_task();
}
