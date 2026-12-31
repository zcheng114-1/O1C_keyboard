#include "ch32v30x.h"
#include "bsp_adc.h"
#include "hid_keyboard_api.h"
#include "key_filter.h"
#include "mag_calib.h"
#include "usbd_comp_kbd_comm.h"

#define HID_ADC_SLOTS 4U
#define HID_ADC_PRESS_DEFAULT 400U
#define HID_ADC_RELEASE_DEFAULT 220U
#define HID_ADC_MIN_HYST 16U
#define HID_ADC_MIN_RT_DELTA 16U

static uint16_t s_press_abs[HID_ADC_SLOTS];
static uint16_t s_release_abs[HID_ADC_SLOTS];
static uint16_t s_rt_release_delta[HID_ADC_SLOTS];
static uint16_t s_rt_press_delta[HID_ADC_SLOTS];
static uint8_t s_slot_usage[HID_ADC_SLOTS] = {0x1AU, 0x1BU, 0x1CU, 0x1DU};
static uint8_t s_latched[HID_ADC_SLOTS];
static uint8_t s_last_usage[HID_ADC_SLOTS];
static uint8_t s_rt_enabled;

/* 参数变更序号：setter 修改参数后递增，UI 据此立即重绘 */
static volatile uint32_t s_param_seq;

/* 快速触发状态：按下期间的峰值、释放后的谷值、是否已完成首次按下 */
static uint16_t s_rt_peak[HID_ADC_SLOTS];
static uint16_t s_rt_valley[HID_ADC_SLOTS];
static uint8_t s_rt_armed[HID_ADC_SLOTS];

/** Vendor IN 行程遥测快照：ADC ISR 写入，USB SOF 只读 */
static volatile uint16_t s_vendor_travel[HID_ADC_SLOTS];

static uint16_t clamp_rt(uint16_t value)
{
    return (value < HID_ADC_MIN_RT_DELTA) ? HID_ADC_MIN_RT_DELTA : value;
}

static void send_keyboard_state(void)
{
    uint8_t i;

    for (i = 0U; i < HID_ADC_SLOTS; ++i) {
        HID_Kbd_SetPhysicalKey((unsigned)i, s_last_usage[i]);
    }
    /* ADC DMA ISR must not touch the USB queue.  The USB ISR flushes this
       request after it has exclusive access to the queue. */
    HID_Kbd_RequestSend();
}

void HID_AdcKeys_Init(void)
{
    uint8_t i;

    HID_Kbd_Init();
    key_filter_init();
    for (i = 0U; i < HID_ADC_SLOTS; ++i) {
        s_press_abs[i] = HID_ADC_PRESS_DEFAULT;
        s_release_abs[i] = HID_ADC_RELEASE_DEFAULT;
        s_rt_release_delta[i] = 1U;
        s_rt_press_delta[i] = 1U;
        s_rt_peak[i] = 0U;
        s_rt_valley[i] = 0U;
        s_rt_armed[i] = 0U;
        s_latched[i] = 0U;
        s_last_usage[i] = 0U;
    }
    s_rt_enabled = 0U;
}

void HID_AdcKeys_Process(void)
{
    uint8_t i;
    uint8_t changed = 0U;
    for (i = 0U; i < HID_ADC_SLOTS; ++i) {
        uint16_t baseline;
        int16_t delta;
        uint16_t ema = key_filter_get(i, &baseline, &delta);
        uint16_t measure = MagCalib_GetMeasureValue(i, ema, delta);
        (void)baseline;

        /* 未校准槽 measure=|delta|，已校准槽为 0..4095 归一化行程 */
        s_vendor_travel[i] = measure;

        if (MagCalib_IsCalibrating(i) != 0U) {
            /* 采集中强制释放，避免校准过程误触发 HID */
            if (s_last_usage[i] != 0U) {
                s_last_usage[i] = 0U;
                changed = 1U;
            }
            continue;
        }

        if (s_rt_enabled != 0U) {
            if (s_latched[i] == 0U) {
                if (s_rt_armed[i] == 0U) {
                    /* 首次按下仍用固定触发点，避免静止时误触发或 0 阈值高频抖动 */
                    uint16_t eff_press = (s_press_abs[i] > HID_ADC_MIN_HYST)
                                             ? s_press_abs[i]
                                             : HID_ADC_MIN_HYST;
                    if (measure >= eff_press) {
                        s_latched[i] = 1U;
                        s_rt_armed[i] = 1U;
                        s_rt_peak[i] = measure;
                    }
                } else {
                    if (measure < s_rt_valley[i]) s_rt_valley[i] = measure;
                    if ((uint32_t)measure >=
                        ((uint32_t)s_rt_valley[i] + s_rt_press_delta[i])) {
                        s_latched[i] = 1U;
                        s_rt_peak[i] = measure;
                    }
                }
            } else {
                uint32_t rel = s_rt_release_delta[i];

                if (measure > s_rt_peak[i]) s_rt_peak[i] = measure;
                if (rel > s_rt_peak[i]) rel = s_rt_peak[i];
                /* 自峰值回退灵敏度即释放；灵敏度大于峰值时按峰值处理，确保能释放 */
                if ((uint32_t)measure + rel <= (uint32_t)s_rt_peak[i]) {
                    s_latched[i] = 0U;
                    s_rt_valley[i] = measure;
                }
            }
        } else {
            /* 运行期强制保持 release < press，避免用户把触发点调到释放点以下时 8 kHz 无限连发 */
            uint16_t eff_press = (s_press_abs[i] > HID_ADC_MIN_HYST)
                                     ? s_press_abs[i]
                                     : HID_ADC_MIN_HYST;
            uint16_t eff_release = s_release_abs[i];
            if (eff_release >= eff_press) {
                eff_release = (uint16_t)(eff_press - HID_ADC_MIN_HYST);
            }
            s_rt_armed[i] = 0U;
            if (s_latched[i] == 0U) {
                if (measure >= eff_press) s_latched[i] = 1U;
            } else if (measure <= eff_release) {
                s_latched[i] = 0U;
            }
        }
        {
            uint8_t usage = (s_latched[i] != 0U) ? s_slot_usage[i] : 0U;
            if (usage != s_last_usage[i]) {
                s_last_usage[i] = usage;
                changed = 1U;
            }
        }
    }
    if (changed != 0U) send_keyboard_state();
}

void HID_AdcKeys_GetVendorDeltas(int16_t out_delta[4])
{
    uint8_t i;
    if (out_delta == 0) return;
    for (i = 0U; i < HID_ADC_SLOTS; ++i) {
        uint16_t baseline;
        out_delta[i] = 0;
        (void)key_filter_get(i, &baseline, &out_delta[i]);
    }
}

void HID_AdcKeys_GetVendorFilterEma(uint16_t out_ema[4])
{
    uint8_t i;
    if (out_ema == 0) return;
    for (i = 0U; i < HID_ADC_SLOTS; ++i) out_ema[i] = key_filter_get(i, 0, 0);
}

void HID_AdcKeys_GetVendorTravel(uint16_t out_travel[4])
{
    uint8_t i;
    if (out_travel == 0) return;
    for (i = 0U; i < HID_ADC_SLOTS; ++i) out_travel[i] = s_vendor_travel[i];
}

void HID_AdcKeys_GetVendorKeys(uint8_t out_keys[4])
{
    uint8_t i;
    if (out_keys == 0) return;
    for (i = 0U; i < HID_ADC_SLOTS; ++i) out_keys[i] = s_last_usage[i];
}

uint8_t HID_AdcKeys_IsSlotCalibrating(uint8_t slot) { return MagCalib_IsCalibrating(slot); }

void HID_AdcKeys_SetSlotThreshold(uint8_t slot, uint8_t is_press, uint16_t value)
{
    if (slot >= HID_ADC_SLOTS) return;
    if (is_press != 0U) s_press_abs[slot] = value;
    else s_release_abs[slot] = value;
    s_param_seq++;
}

uint16_t HID_AdcKeys_GetSlotThreshold(uint8_t slot, uint8_t is_press)
{
    if (slot >= HID_ADC_SLOTS) return 0U;
    return (is_press != 0U) ? s_press_abs[slot] : s_release_abs[slot];
}

void HID_AdcKeys_SetSlotUsage(uint8_t slot, uint8_t usage)
{
    if (slot < HID_ADC_SLOTS) {
        s_slot_usage[slot] = usage;
        s_param_seq++;
    }
}

uint8_t HID_AdcKeys_GetSlotUsage(uint8_t slot)
{
    return (slot < HID_ADC_SLOTS) ? s_slot_usage[slot] : 0U;
}

void HID_AdcKeys_SetRtEnabled(uint8_t enabled)
{
    uint8_t i;

    /* 与 ADC 中断中的 RT 判定共用状态，切换时短暂关中断保证一致 */
    __disable_irq();
    s_rt_enabled = (enabled != 0U) ? 1U : 0U;
    for (i = 0U; i < HID_ADC_SLOTS; ++i) {
        s_rt_peak[i] = 0U;
        s_rt_valley[i] = 0U;
        s_rt_armed[i] = 0U;
    }
    __enable_irq();
    s_param_seq++;
}
uint8_t HID_AdcKeys_GetRtEnabled(void) { return s_rt_enabled; }

void HID_AdcKeys_SetRtSensitivity(uint8_t slot, uint16_t delta)
{
    uint8_t i;
    delta = clamp_rt(delta);
    if (slot == 0xFFU) {
        for (i = 0U; i < HID_ADC_SLOTS; ++i) {
            s_rt_release_delta[i] = delta;
            s_rt_press_delta[i] = delta;
        }
    } else if (slot < HID_ADC_SLOTS) {
        s_rt_release_delta[slot] = delta;
        s_rt_press_delta[slot] = delta;
    }
    s_param_seq++;
}

void HID_AdcKeys_SetRtReleaseDelta(uint8_t slot, uint16_t delta)
{
    uint8_t i;
    delta = clamp_rt(delta);
    if (slot == 0xFFU) {
        for (i = 0U; i < HID_ADC_SLOTS; ++i) s_rt_release_delta[i] = delta;
    } else if (slot < HID_ADC_SLOTS) s_rt_release_delta[slot] = delta;
    s_param_seq++;
}

uint16_t HID_AdcKeys_GetRtReleaseDelta(uint8_t slot)
{
    return (slot < HID_ADC_SLOTS) ? s_rt_release_delta[slot] : 0U;
}

void HID_AdcKeys_SetRtPressDelta(uint8_t slot, uint16_t delta)
{
    uint8_t i;
    delta = clamp_rt(delta);
    if (slot == 0xFFU) {
        for (i = 0U; i < HID_ADC_SLOTS; ++i) s_rt_press_delta[i] = delta;
    } else if (slot < HID_ADC_SLOTS) s_rt_press_delta[slot] = delta;
    s_param_seq++;
}

uint32_t HID_AdcKeys_GetParamSeq(void)
{
    return s_param_seq;
}

uint16_t HID_AdcKeys_GetRtPressDelta(uint8_t slot)
{
    return (slot < HID_ADC_SLOTS) ? s_rt_press_delta[slot] : 0U;
}

