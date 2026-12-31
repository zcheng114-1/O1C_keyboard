/**
  ******************************************************************************
  * @file    user_param_flash.c
  * @brief   用户参数片内 Flash 持久化（CH32V307 参数页）
  *
  * 存储位置：BOARD_PARAM_PAGE_ADDRESS（256 KB Flash 最后一页，4 KB 擦除）
  * 布局沿用参考工程 schema v4（73 字节 + CRC32）：阈值、RT、键码、磁轴校准端点。
  * 上电 UserParam_LoadAndApply() 加载；上位机 COMMIT 或校准完成后防抖保存。
  ******************************************************************************
  */
#include "user_param_flash.h"

#include "board.h"
#include "bsp_clock.h"
#include "bsp_flash.h"
#include "bsp_ws2812.h"
#include "encoder.h"
#include "hid_adc_keys.h"
#include "mag_calib.h"
#include "usbd_comp_kbd_comm.h"

#include <string.h>

#define USER_PARAM_MAGIC        0x4F555043UL
#define USER_PARAM_VERSION_V4   0x0004U
#define USER_PARAM_V4_CRC_BYTES 69U
#define USER_PARAM_VERSION      0x0005U
#define USER_PARAM_CRC_BYTES    71U
#define USER_PARAM_UI_CFG_VALID 0x5AU

/** 兼容旧版 v4 布局（73 字节），升级固件后无缝保留原有磁轴校准与阈值 */
typedef struct __attribute__((packed)) {
    uint32_t magic;
    uint16_t version;
    uint8_t ui_cfg_valid;
    uint8_t ui_rate_code;
    uint16_t press_abs[4];
    uint16_t release_abs[4];
    uint8_t rt_enable;
    uint8_t ui_brightness;
    uint16_t rt_release_delta[4];
    uint16_t rt_press_delta[4];
    uint8_t slot_usage[4];
    uint16_t cal_rest[4];
    uint16_t cal_bottom[4];
    uint8_t cal_valid_mask;
    uint8_t cal_flags[4];
    uint16_t reserved2;
    uint32_t crc32;
} UserParamStoredV4_t;

/** v5 布局（75 字节）：在 v4 基础上扩展 EC11 按键与旋钮顺/逆时针映射 */
typedef struct __attribute__((packed)) {
    uint32_t magic;
    uint16_t version;
    uint8_t ui_cfg_valid;
    uint8_t ui_rate_code;
    uint16_t press_abs[4];
    uint16_t release_abs[4];
    uint8_t rt_enable;
    uint8_t ui_brightness;
    uint16_t rt_release_delta[4];
    uint16_t rt_press_delta[4];
    uint8_t slot_usage[4];
    uint16_t cal_rest[4];
    uint16_t cal_bottom[4];
    uint8_t cal_valid_mask;
    uint8_t cal_flags[4];
    uint8_t enc_key_usage;
    uint8_t enc_cw_action;
    uint8_t enc_ccw_action;
    uint8_t reserved2;
    uint32_t crc32;
} UserParamStored_t;

_Static_assert(sizeof(UserParamStoredV4_t) == 73U, "UserParamStoredV4_t size");
_Static_assert(sizeof(UserParamStored_t) == 75U, "UserParamStored_t size");

uint32_t UserParam_Crc32Update(uint32_t crc, const uint8_t *data, uint32_t len)
{
    uint32_t i;
    uint32_t j;

    for (i = 0U; i < len; i++) {
        crc ^= (uint32_t)data[i];
        for (j = 0U; j < 8U; j++) {
            uint32_t m = crc & 1U;

            crc >>= 1;
            if (m != 0U) {
                crc ^= 0xEDB88320U;
            }
        }
    }
    return crc;
}

uint32_t UserParam_Crc32(const uint8_t *data, uint32_t len)
{
    return ~UserParam_Crc32Update(0xFFFFFFFFU, data, len);
}

static uint32_t crc32_ieee(const uint8_t *data, uint32_t len)
{
    return UserParam_Crc32(data, len);
}

static void apply_common(uint8_t ui_cfg_valid, uint8_t ui_rate_code,
                         uint8_t ui_brightness, uint8_t rt_enable,
                         const uint16_t press_abs[4], const uint16_t release_abs[4],
                         const uint16_t rt_release_delta[4], const uint16_t rt_press_delta[4],
                         const uint8_t slot_usage[4], const uint16_t cal_rest[4],
                         const uint16_t cal_bottom[4], uint8_t cal_valid_mask,
                         const uint8_t cal_flags[4])
{
    uint8_t i;
    MagCalibStored_t cal;

    for (i = 0U; i < 4U; i++) {
        HID_AdcKeys_SetSlotThreshold(i, 1U, press_abs[i]);
        HID_AdcKeys_SetSlotThreshold(i, 0U, release_abs[i]);
        HID_AdcKeys_SetRtReleaseDelta(i, rt_release_delta[i]);
        HID_AdcKeys_SetRtPressDelta(i, rt_press_delta[i]);
        HID_AdcKeys_SetSlotUsage(i, slot_usage[i]);
        cal.cal_rest[i] = cal_rest[i];
        cal.cal_bottom[i] = cal_bottom[i];
        cal.cal_flags[i] = cal_flags[i];
    }
    HID_AdcKeys_SetRtEnabled(rt_enable);

    cal.cal_valid_mask = cal_valid_mask;
    MagCalib_LoadFromStored(&cal);

    if (ui_cfg_valid == USER_PARAM_UI_CFG_VALID) {
        WS2812B_SetBrightness(ui_brightness);
        usbd_comp_set_heartbeat_rate_hz((ui_rate_code != 0U) ? USBD_COMP_HEARTBEAT_RATE_8K_HZ
                                                             : USBD_COMP_HEARTBEAT_RATE_1K_HZ);
    }
}

static void apply_stored(const UserParamStored_t *p)
{
    apply_common(p->ui_cfg_valid, p->ui_rate_code, p->ui_brightness, p->rt_enable,
                 p->press_abs, p->release_abs, p->rt_release_delta, p->rt_press_delta,
                 p->slot_usage, p->cal_rest, p->cal_bottom, p->cal_valid_mask, p->cal_flags);
    Encoder_SetKeyUsage(p->enc_key_usage);
    Encoder_SetCwAction(p->enc_cw_action);
    Encoder_SetCcwAction(p->enc_ccw_action);
}

static void build_stored(UserParamStored_t *out)
{
    uint8_t i;
    MagCalibStored_t cal;

    (void)memset(out, 0, sizeof(*out));
    out->magic = USER_PARAM_MAGIC;
    out->version = USER_PARAM_VERSION;
    out->ui_cfg_valid = USER_PARAM_UI_CFG_VALID;
    out->ui_rate_code = (usbd_comp_get_heartbeat_rate_hz() >= USBD_COMP_HEARTBEAT_RATE_8K_HZ) ? 1U : 0U;
    out->ui_brightness = WS2812B_GetBrightness();
    out->rt_enable = HID_AdcKeys_GetRtEnabled();
    for (i = 0U; i < 4U; i++) {
        out->press_abs[i] = HID_AdcKeys_GetSlotThreshold(i, 1U);
        out->release_abs[i] = HID_AdcKeys_GetSlotThreshold(i, 0U);
        out->rt_release_delta[i] = HID_AdcKeys_GetRtReleaseDelta(i);
        out->rt_press_delta[i] = HID_AdcKeys_GetRtPressDelta(i);
        out->slot_usage[i] = HID_AdcKeys_GetSlotUsage(i);
    }

    MagCalib_GetStored(&cal);
    for (i = 0U; i < 4U; i++) {
        out->cal_rest[i] = cal.cal_rest[i];
        out->cal_bottom[i] = cal.cal_bottom[i];
        out->cal_flags[i] = cal.cal_flags[i];
    }
    out->cal_valid_mask = cal.cal_valid_mask;
    out->enc_key_usage = Encoder_GetKeyUsage();
    out->enc_cw_action = Encoder_GetCwAction();
    out->enc_ccw_action = Encoder_GetCcwAction();
    out->crc32 = crc32_ieee((const uint8_t *)out, USER_PARAM_CRC_BYTES);
}

void UserParam_LoadAndApply(void)
{
    const UserParamStored_t *p = (const UserParamStored_t *)BOARD_PARAM_PAGE_ADDRESS;

    MagCalib_Init();
    if (p->magic != USER_PARAM_MAGIC) {
        return;
    }
    if (p->version == USER_PARAM_VERSION) {
        if (crc32_ieee((const uint8_t *)p, USER_PARAM_CRC_BYTES) != p->crc32) {
            return;
        }
        apply_stored(p);
    } else if (p->version == USER_PARAM_VERSION_V4) {
        const UserParamStoredV4_t *v4 = (const UserParamStoredV4_t *)BOARD_PARAM_PAGE_ADDRESS;
        if (crc32_ieee((const uint8_t *)v4, USER_PARAM_V4_CRC_BYTES) != v4->crc32) {
            return;
        }
        apply_common(v4->ui_cfg_valid, v4->ui_rate_code, v4->ui_brightness, v4->rt_enable,
                     v4->press_abs, v4->release_abs, v4->rt_release_delta, v4->rt_press_delta,
                     v4->slot_usage, v4->cal_rest, v4->cal_bottom, v4->cal_valid_mask, v4->cal_flags);
    }
}

uint8_t UserParam_SaveNow(void)
{
    UserParamStored_t tmp;

    build_stored(&tmp);
    return bsp_flash_write_page(BOARD_PARAM_PAGE_ADDRESS, &tmp, sizeof(tmp));
}

static uint8_t s_dirty;
static uint32_t s_save_after_tick;

#define USER_PARAM_SAVE_DEBOUNCE_MS 400U

void UserParam_MarkDirty(void)
{
    s_dirty = 1U;
    s_save_after_tick = bsp_millis() + USER_PARAM_SAVE_DEBOUNCE_MS;
}

void UserParam_Process(void)
{
    if (s_dirty == 0U) {
        return;
    }
    if ((int32_t)(bsp_millis() - s_save_after_tick) < 0) {
        return;
    }
    (void)UserParam_SaveNow();
    s_dirty = 0U;
}
