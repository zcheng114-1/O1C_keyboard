#include "ui_config.h"
#include <stdio.h>
#include <string.h>
#include "board.h"
#include "bsp_clock.h"
#include "bsp_ws2812.h"
#include "ch32v30x_gpio.h"
#include "display.h"
#include "encoder.h"
#include "hid_adc_keys.h"
#include "hid_keyboard_api.h"
#include "key_filter.h"
#include "mag_calib.h"
#include "media_player.h"
#include "media_store.h"
#include "usbd_comp_kbd_comm.h"
#include "user_param_flash.h"

#define UI_KEY_DEBOUNCE_MS     5U
#define UI_KEY_LONG_PRESS_MS   3000U
#define UI_KEY_MIN_SHORT_MS    30U
#define UI_BRIGHTNESS_STEP     8
#define UI_MENU_ITEM_COUNT     6U
#define UI_MENU_BRIGHTNESS     0U
#define UI_MENU_RATE           1U
#define UI_MENU_RT             2U
#define UI_MENU_CAL            3U
#define UI_MENU_SCREEN_OFF     4U
#define UI_MENU_MEDIA          5U
#define UI_CAL_SAMPLE_MS       50U

/* RT 灵敏度：行程 0..4095 对应约 3.5 mm，1 mm≈1170 单位，0.1 mm≈117 单位 */
#define UI_RT_STEP_UNITS       117U
#define UI_RT_MIN_STEPS        1U
#define UI_RT_MAX_STEPS        20U
#define UI_RT_FIELD_ENABLE     0U
#define UI_RT_FIELD_COUNT      5U

typedef enum {
    UI_STATE_MAIN = 0,
    UI_STATE_MENU,
    UI_STATE_BRIGHTNESS,
    UI_STATE_RATE,
    UI_STATE_RT,
    UI_STATE_CAL,
    UI_STATE_CAL_EXIT,
    UI_STATE_MEDIA,
    UI_STATE_SCREEN_OFF
} ui_state_t;

static volatile ui_state_t s_state = UI_STATE_MAIN;
static uint8_t s_menu_index;
static uint8_t s_brightness;
static uint16_t s_rate_hz;
static uint16_t s_rate_sel;
static int32_t s_enc_last;
static uint8_t s_rt_enabled_sel;
static uint8_t s_rt_field;
static uint16_t s_rt_sens_steps[4];
static uint8_t s_cal_channel;
static uint8_t s_cal_active;
static uint8_t s_cal_backup_valid;
static uint16_t s_cal_height_mm10;
static uint8_t s_cal_curve[DISPLAY_CAL_CURVE_POINTS];
static uint32_t s_cal_sample_ms;
static MagCalibStored_t s_cal_backup;
static MagCalibStored_t s_cal_session_backup;
static uint16_t s_cal_press_backup[4];
static uint16_t s_cal_release_backup[4];
static uint8_t s_cal_session_dirty;
static uint8_t s_cal_exit_keep;
static uint8_t s_media_sel_idx;
static uint8_t s_media_play_on;
static uint32_t s_param_seq_last;

static uint8_t s_key_raw = 1U;
static uint8_t s_key_stable = 1U;
static uint32_t s_key_change_ms;
static uint32_t s_key_press_ms;
static uint8_t s_key_long_done;

static uint16_t ui_rt_delta_to_steps(uint16_t delta)
{
    uint32_t steps = ((uint32_t)delta + (UI_RT_STEP_UNITS / 2U)) / UI_RT_STEP_UNITS;

    if (steps < UI_RT_MIN_STEPS) steps = UI_RT_MIN_STEPS;
    if (steps > UI_RT_MAX_STEPS) steps = UI_RT_MAX_STEPS;
    return (uint16_t)steps;
}

static void ui_render(void)
{
    char line0[20];
    char line1[20];
    char line2[20];
    const char *items[UI_MENU_ITEM_COUNT];

    switch (s_state) {
    case UI_STATE_MENU:
        snprintf(line0, sizeof(line0), "RGB BRIGHT %3u",
                 (unsigned)WS2812B_GetBrightness());
        snprintf(line1, sizeof(line1), "RATE %s",
                 (usbd_comp_get_heartbeat_rate_hz() >= USBD_COMP_HEARTBEAT_RATE_8K_HZ) ? "8K" : "1K");
        items[UI_MENU_BRIGHTNESS] = line0;
        items[UI_MENU_RATE] = line1;
        snprintf(line2, sizeof(line2), "RT %s",
                 (HID_AdcKeys_GetRtEnabled() != 0U) ? "ON" : "OFF");
        items[UI_MENU_RT] = line2;
        items[UI_MENU_CAL] = "MAG CAL";
        items[UI_MENU_SCREEN_OFF] = "SCREEN OFF";
        items[UI_MENU_MEDIA] = "MEDIA";
        display_menu_screen(s_menu_index, items, (uint8_t)UI_MENU_ITEM_COUNT);
        break;

    case UI_STATE_BRIGHTNESS:
        display_brightness_screen(s_brightness);
        break;

    case UI_STATE_RATE:
        display_rate_screen(s_rate_sel);
        break;

    case UI_STATE_RT:
        display_rt_screen(s_rt_enabled_sel, s_rt_field, s_rt_sens_steps);
        break;

    case UI_STATE_CAL: {
        const char *status;
        uint8_t report = MagCalib_GetReportStatus();

        if (s_cal_active != 0U) {
            switch (report & 0x7FU) {
            case MAG_CAL_REPORT_UI_WAIT_REST: status = "REST"; break;
            case MAG_CAL_REPORT_UI_PRESS_BOTTOM: status = "PRESS"; break;
            case MAG_CAL_REPORT_UI_RELEASE: status = "RELEASE"; break;
            default: status = "CAL"; break;
            }
        } else if ((report & MAG_CAL_REPORT_ERR_FLAG) != 0U) {
            status = "ERR";
        } else if (MagCalib_IsValid(s_cal_channel) != 0U) {
            status = "OK";
        } else {
            status = "IDLE";
        }

        display_cal_screen(s_cal_channel, status, s_cal_active,
                           s_cal_height_mm10, s_cal_curve);
        break;
    }

    case UI_STATE_CAL_EXIT:
        display_cal_exit_screen(s_cal_exit_keep);
        break;

    case UI_STATE_MEDIA: {
        uint8_t count = MediaStore_GetValidCount();
        const MediaAssetEntry_t *entry = (count != 0U) ? MediaStore_GetValidAt(s_media_sel_idx) : 0;
        const char *label = (entry != 0) ? entry->label : "";
        uint8_t bad = ((entry != 0) && (entry->id == MediaStore_GetSelectedId()) &&
                       (MediaPlayer_IsBad() != 0U)) ? 1U : 0U;

        display_media_screen(s_media_sel_idx, count, label, s_media_play_on, bad);
        break;
    }

    case UI_STATE_SCREEN_OFF:
        break;

    case UI_STATE_MAIN:
    default:
        /* 媒体自动播放开启且有选中资源时由 MediaPlayer 直接接管主界面，避免闪出 O1C */
        if ((MediaStore_GetAutoplay() == 0U) ||
            (MediaStore_GetSelectedId() == 0U) ||
            (MediaPlayer_IsBad() != 0U)) {
            display_main_screen();
        }
        break;
    }
}

static void ui_set_state(ui_state_t state)
{
    s_state = state;

    /* 进入设置页/熄屏前丢弃主页面期间累积的旋钮步数 */
    if (state != UI_STATE_MAIN) {
        s_enc_last = Encoder_GetNetSteps(&g_encoder);
    }

    if (state == UI_STATE_MAIN) {
        Encoder_SetHidOutput(1U);
    } else {
        Encoder_SetHidOutput(0U);
        HID_Kbd_SetPhysicalKey(HID_PHYS_ENC_KEY, 0U);
        HID_Kbd_RequestSend();
    }

    ui_render();
}

/* 进入 RT 设置：从 HID 参数层读取当前开关与各通道灵敏度 */
static void ui_rt_enter(void)
{
    uint8_t i;

    s_rt_enabled_sel = HID_AdcKeys_GetRtEnabled();
    s_rt_field = UI_RT_FIELD_ENABLE;
    for (i = 0U; i < 4U; i++) {
        s_rt_sens_steps[i] = ui_rt_delta_to_steps(HID_AdcKeys_GetRtPressDelta(i));
    }
    ui_set_state(UI_STATE_RT);
}

static void ui_cal_curve_reset(void)
{
    memset(s_cal_curve, 31, sizeof(s_cal_curve));
    s_cal_height_mm10 = 0U;
}

/* 进入校准页：若已有自动校准在跑，则同步到对应通道 */
static void ui_cal_enter(void)
{
    uint8_t active_slot;

    s_cal_active = 0U;
    s_cal_backup_valid = 0U;

    /* 记录进入校准页时的标定与阈值，退出选择“放弃”时恢复 */
    MagCalib_GetStored(&s_cal_session_backup);
    for (active_slot = 0U; active_slot < 4U; active_slot++) {
        s_cal_press_backup[active_slot] = HID_AdcKeys_GetSlotThreshold(active_slot, 1U);
        s_cal_release_backup[active_slot] = HID_AdcKeys_GetSlotThreshold(active_slot, 0U);
    }
    s_cal_session_dirty = 0U;
    s_cal_exit_keep = 1U;

    active_slot = MagCalib_GetAutoActiveSlot();
    if ((MagCalib_IsAutoActive() != 0U) && (active_slot < 4U)) {
        s_cal_channel = active_slot;
        s_cal_active = 1U;
    }

    ui_cal_curve_reset();
    s_cal_sample_ms = bsp_millis();
    ui_set_state(UI_STATE_CAL);
}

static void ui_cal_start(void)
{
    if (MagCalib_IsAutoActive() != 0U) {
        return;
    }

    /* 先备份当前标定，便于中止或失败时恢复 */
    MagCalib_GetStored(&s_cal_backup);
    if (MagCalib_AutoStart(s_cal_channel) != MAG_CALIB_OK) {
        return;
    }

    s_cal_backup_valid = 1U;
    s_cal_active = 1U;
    ui_cal_curve_reset();
    s_cal_sample_ms = bsp_millis();
    ui_render();
}

/* 自动校准已结束时处理结果：失败则恢复旧标定，成功保留新标定 */
static void ui_cal_sync_finish(void)
{
    if ((s_cal_active != 0U) && (MagCalib_IsAutoActive() == 0U)) {
        uint8_t report = MagCalib_GetReportStatus();

        if ((report & MAG_CAL_REPORT_ERR_FLAG) != 0U) {
            /* 失败/超时：恢复启动前的标定 */
            if (s_cal_backup_valid != 0U) {
                MagCalib_LoadFromStored(&s_cal_backup);
                MagCalib_ApplyRestBaseline();
            }
        } else if (MagCalib_IsValid(s_cal_channel) != 0U) {
            /* 本次会话有成功校准，退出时询问是否保留 */
            s_cal_session_dirty = 1U;
        }
        s_cal_backup_valid = 0U;
        s_cal_active = 0U;
    }
}

static void ui_cal_abort(void)
{
    if (s_cal_active == 0U) {
        return;
    }

    MagCalib_AutoAbort();
    if (s_cal_backup_valid != 0U) {
        MagCalib_LoadFromStored(&s_cal_backup);
        MagCalib_ApplyRestBaseline();
        s_cal_backup_valid = 0U;
    }
    s_cal_active = 0U;
    ui_render();
}

/* 请求退出校准页：停止进行中的校准，有新的成功标定时进入保留确认 */
static void ui_cal_request_exit(void)
{
    ui_cal_sync_finish();
    if (s_cal_active != 0U) {
        ui_cal_abort();
    }
    if (s_cal_session_dirty == 0U) {
        ui_set_state(UI_STATE_MENU);
        return;
    }
    s_cal_exit_keep = 1U;
    ui_set_state(UI_STATE_CAL_EXIT);
}

/* 确认退出：保留则写入 Flash；放弃则恢复进入校准页前的标定并写回 */
static void ui_cal_exit_confirm(uint8_t keep)
{
    if (s_cal_session_dirty != 0U) {
        if (keep != 0U) {
            (void)UserParam_SaveNow();
        } else {
            uint8_t i;

            MagCalib_LoadFromStored(&s_cal_session_backup);
            for (i = 0U; i < 4U; i++) {
                HID_AdcKeys_SetSlotThreshold(i, 1U, s_cal_press_backup[i]);
                HID_AdcKeys_SetSlotThreshold(i, 0U, s_cal_release_backup[i]);
            }
            MagCalib_ApplyRestBaseline();
            (void)UserParam_SaveNow();
        }
    }
    s_cal_session_dirty = 0U;
    s_cal_backup_valid = 0U;
    s_cal_active = 0U;
    ui_set_state(UI_STATE_MENU);
}

/* 进入 MEDIA 设置页：同步当前选中资源下标与播放开关（浏览过程不写 Flash） */
static void ui_media_enter(void)
{
    uint8_t count = MediaStore_GetValidCount();
    uint8_t sel_id = MediaStore_GetSelectedId();
    uint8_t i;

    s_media_sel_idx = 0U;
    s_media_play_on = MediaStore_GetAutoplay();
    for (i = 0U; i < count; i++) {
        const MediaAssetEntry_t *e = MediaStore_GetValidAt(i);
        if (e != 0 && e->id == sel_id) {
            s_media_sel_idx = i;
            break;
        }
    }
    ui_set_state(UI_STATE_MEDIA);
}

static void ui_media_apply_and_exit(uint8_t toggle_play)
{
    uint8_t count = MediaStore_GetValidCount();
    uint8_t sel_id = 0U;
    uint8_t cur_id = MediaStore_GetSelectedId();
    uint8_t play_on = s_media_play_on;

    if (count != 0U) {
        const MediaAssetEntry_t *e = MediaStore_GetValidAt(s_media_sel_idx);
        if (e != 0) {
            sel_id = e->id;
        }
        if (toggle_play != 0U) {
            if (sel_id != 0U && sel_id != cur_id) {
                /* 切换到新资源时直接开启播放，避免误把播放状态翻转成 OFF 退回 O1C */
                play_on = 1U;
            } else {
                /* 停留在当前资源上短按，才翻转 PLAY ON/OFF */
                play_on = (play_on != 0U) ? 0U : 1U;
            }
        }
    } else {
        play_on = 0U;
    }

    (void)MediaStore_SetConfig(sel_id, play_on);
    MediaPlayer_NotifyConfigChanged();
    ui_set_state(UI_STATE_MAIN);
}

/* 关闭屏幕：先切换状态，再发 display off 并清空显存 */
static void ui_screen_off(void)
{
    ui_set_state(UI_STATE_SCREEN_OFF);
    display_screen_off();
}

/* 长按唤醒：整屏刷新后打开显示并进入 CONFIG */
static void ui_screen_wake(void)
{
    s_menu_index = UI_MENU_BRIGHTNESS;
    display_force_full();
    ui_set_state(UI_STATE_MENU);
    display_screen_on();
}

/* 校准页周期任务：采样当前通道滤波值、换算高度并滚动更新曲线 */
static void ui_cal_sample_task(void)
{
    uint16_t ema;
    int16_t delta;
    uint16_t measure;
    uint16_t mm10;
    uint8_t y;

    if (s_state != UI_STATE_CAL) {
        return;
    }

    ui_cal_sync_finish();

    if ((uint32_t)(bsp_millis() - s_cal_sample_ms) < UI_CAL_SAMPLE_MS) {
        return;
    }
    s_cal_sample_ms = bsp_millis();

    ema = key_filter_get(s_cal_channel, NULL, &delta);
    measure = MagCalib_GetMeasureValue(s_cal_channel, ema, delta);
    mm10 = (uint16_t)(((uint32_t)measure * 35U) / MAG_CALIB_TRAVEL_MAX);
    if (mm10 > 35U) {
        mm10 = 35U;
    }
    s_cal_height_mm10 = mm10;

    /* 0 mm 在底部（y=31），3.5 mm 在顶部（y=0） */
    y = (uint8_t)(31U - (((uint16_t)mm10 * 31U) / 35U));

    memmove(&s_cal_curve[0], &s_cal_curve[1],
            (size_t)(DISPLAY_CAL_CURVE_POINTS - 1U));
    s_cal_curve[DISPLAY_CAL_CURVE_POINTS - 1U] = y;

    ui_render();
}

/* 参数层变化后立即刷新当前设置页（上位机 RT/阈值等修改） */
static void ui_param_refresh(void)
{
    uint32_t seq = HID_AdcKeys_GetParamSeq();
    uint8_t i;

    if (seq == s_param_seq_last) {
        return;
    }
    s_param_seq_last = seq;

    switch (s_state) {
    case UI_STATE_MENU:
        ui_render();
        break;

    case UI_STATE_RT:
        s_rt_enabled_sel = HID_AdcKeys_GetRtEnabled();
        for (i = 0U; i < 4U; i++) {
            s_rt_sens_steps[i] = ui_rt_delta_to_steps(HID_AdcKeys_GetRtPressDelta(i));
        }
        ui_render();
        break;

    case UI_STATE_BRIGHTNESS:
        s_brightness = WS2812B_GetBrightness();
        ui_render();
        break;

    case UI_STATE_RATE: {
        uint16_t rate = usbd_comp_get_heartbeat_rate_hz();

        if (rate != s_rate_hz) {
            s_rate_hz = rate;
            s_rate_sel = rate;
            ui_render();
        }
        break;
    }

    case UI_STATE_CAL:
    case UI_STATE_CAL_EXIT:
        ui_render();
        break;

    default:
        break;
    }
}

static void ui_short_press(void)
{
    switch (s_state) {
    case UI_STATE_MENU:
        if (s_menu_index == UI_MENU_BRIGHTNESS) {
            ui_set_state(UI_STATE_BRIGHTNESS);
        } else if (s_menu_index == UI_MENU_RATE) {
            s_rate_sel = s_rate_hz;
            ui_set_state(UI_STATE_RATE);
        } else if (s_menu_index == UI_MENU_RT) {
            ui_rt_enter();
        } else if (s_menu_index == UI_MENU_CAL) {
            ui_cal_enter();
        } else if (s_menu_index == UI_MENU_MEDIA) {
            ui_media_enter();
        } else {
            ui_screen_off();
        }
        break;

    case UI_STATE_BRIGHTNESS:
        /* 亮度已实时生效，短按确认并写入参数页后返回菜单 */
        UserParam_MarkDirty();
        ui_set_state(UI_STATE_MENU);
        break;

    case UI_STATE_RATE:
        s_rate_hz = s_rate_sel;
        usbd_comp_set_heartbeat_rate_hz(s_rate_hz);
        UserParam_MarkDirty();
        ui_set_state(UI_STATE_MENU);
        break;

    case UI_STATE_RT:
        if (s_rt_field < (UI_RT_FIELD_COUNT - 1U)) {
            s_rt_field++;
            ui_render();
        } else {
            UserParam_MarkDirty();
            ui_set_state(UI_STATE_MENU);
        }
        break;

    case UI_STATE_CAL: {
        uint8_t was_active = s_cal_active;

        ui_cal_sync_finish();
        if (s_cal_active != 0U) {
            ui_cal_abort();
        } else if (was_active == 0U) {
            ui_cal_start();
        } else {
            /* 本次按下用于确认刚完成的校准结果 */
            ui_render();
        }
        break;
    }

    case UI_STATE_CAL_EXIT:
        ui_cal_exit_confirm(s_cal_exit_keep);
        break;

    case UI_STATE_MEDIA:
        ui_media_apply_and_exit(1U);
        break;

    case UI_STATE_MAIN:
    default:
        break;
    }
}

static void ui_long_press(void)
{
    if (s_state == UI_STATE_MAIN) {
        s_menu_index = UI_MENU_BRIGHTNESS;
        ui_set_state(UI_STATE_MENU);
    } else if (s_state == UI_STATE_SCREEN_OFF) {
        ui_screen_wake();
    } else if (s_state == UI_STATE_CAL) {
        ui_cal_request_exit();
    } else if (s_state == UI_STATE_CAL_EXIT) {
        ui_set_state(UI_STATE_CAL);
    } else if (s_state == UI_STATE_MEDIA) {
        ui_media_apply_and_exit(0U);
    } else {
        ui_set_state(UI_STATE_MAIN);
    }
}

static void ui_key_scan(uint32_t now)
{
    uint8_t pressed = (GPIO_ReadInputDataBit(BOARD_ENC_KEY_PORT, BOARD_ENC_KEY_PIN) == Bit_RESET) ? 1U : 0U;

    if (pressed != s_key_raw) {
        s_key_raw = pressed;
        s_key_change_ms = now;
    }

    if ((uint32_t)(now - s_key_change_ms) < UI_KEY_DEBOUNCE_MS) {
        return;
    }

    if (s_key_stable != s_key_raw) {
        s_key_stable = s_key_raw;
        if (s_key_stable != 0U) {
            s_key_press_ms = now;
            s_key_long_done = 0U;
        } else {
            uint32_t held = now - s_key_press_ms;

            if ((s_key_long_done == 0U) && (held >= UI_KEY_MIN_SHORT_MS)) {
                ui_short_press();
            }
            s_key_long_done = 0U;
        }
    }

    if ((s_key_stable != 0U) && (s_key_long_done == 0U) &&
        ((uint32_t)(now - s_key_press_ms) >= UI_KEY_LONG_PRESS_MS)) {
        s_key_long_done = 1U;
        ui_long_press();
    }
}

static void ui_encoder_scan(void)
{
    int32_t steps = Encoder_GetNetSteps(&g_encoder);
    int32_t delta = steps - s_enc_last;

    if (delta == 0) {
        return;
    }
    s_enc_last = steps;

    /* 旋钮方向与计数方向相反，统一在此取反 */
    delta = -delta;

    switch (s_state) {
    case UI_STATE_MENU: {
        int32_t index = (int32_t)s_menu_index + ((delta > 0) ? 1 : -1);

        if (index < 0) {
            index = (int32_t)UI_MENU_ITEM_COUNT - 1;
        }
        if (index >= (int32_t)UI_MENU_ITEM_COUNT) {
            index = 0;
        }
        s_menu_index = (uint8_t)index;
        ui_render();
        break;
    }

    case UI_STATE_BRIGHTNESS: {
        int32_t value = (int32_t)s_brightness + (delta * UI_BRIGHTNESS_STEP);

        if (value < 0) {
            value = 0;
        }
        if (value > 255) {
            value = 255;
        }
        s_brightness = (uint8_t)value;
        WS2812B_SetBrightness(s_brightness);
        ui_render();
        break;
    }

    case UI_STATE_RATE:
        s_rate_sel = (s_rate_sel >= USBD_COMP_HEARTBEAT_RATE_8K_HZ)
                         ? USBD_COMP_HEARTBEAT_RATE_1K_HZ
                         : USBD_COMP_HEARTBEAT_RATE_8K_HZ;
        ui_render();
        break;

    case UI_STATE_RT: {
        if (s_rt_field == UI_RT_FIELD_ENABLE) {
            uint8_t enabled = (delta > 0) ? 1U : 0U;

            if (enabled != s_rt_enabled_sel) {
                s_rt_enabled_sel = enabled;
                HID_AdcKeys_SetRtEnabled(enabled);
                UserParam_MarkDirty();
                ui_render();
            }
        } else {
            uint8_t ch = (uint8_t)(s_rt_field - 1U);
            int32_t steps = (int32_t)s_rt_sens_steps[ch] + delta;

            if (steps < (int32_t)UI_RT_MIN_STEPS) steps = (int32_t)UI_RT_MIN_STEPS;
            if (steps > (int32_t)UI_RT_MAX_STEPS) steps = (int32_t)UI_RT_MAX_STEPS;
            if ((uint16_t)steps != s_rt_sens_steps[ch]) {
                s_rt_sens_steps[ch] = (uint16_t)steps;
                HID_AdcKeys_SetRtSensitivity(ch,
                    (uint16_t)(steps * (int32_t)UI_RT_STEP_UNITS));
                UserParam_MarkDirty();
                ui_render();
            }
        }
        break;
    }

    case UI_STATE_CAL:
        if (s_cal_active == 0U) {
            int32_t ch = (int32_t)s_cal_channel + ((delta > 0) ? 1 : -1);

            if (ch < 0) ch = 3;
            if (ch > 3) ch = 0;
            s_cal_channel = (uint8_t)ch;
            ui_cal_curve_reset();
            s_cal_sample_ms = bsp_millis();
            ui_render();
        }
        break;

    case UI_STATE_CAL_EXIT:
        s_cal_exit_keep = (delta > 0) ? 1U : 0U;
        ui_render();
        break;

    case UI_STATE_MEDIA: {
        uint8_t count = MediaStore_GetValidCount();
        if (count > 1U) {
            int32_t idx = (int32_t)s_media_sel_idx + ((delta > 0) ? 1 : -1);
            if (idx < 0) idx = (int32_t)count - 1;
            if (idx >= (int32_t)count) idx = 0;
            s_media_sel_idx = (uint8_t)idx;
            ui_render();
        }
        break;
    }

    case UI_STATE_MAIN:
    default:
        break;
    }
}

void UI_Init(void)
{
    s_menu_index = 0U;
    s_brightness = WS2812B_GetBrightness();
    s_rate_hz = usbd_comp_get_heartbeat_rate_hz();
    s_rate_sel = s_rate_hz;
    s_enc_last = Encoder_GetNetSteps(&g_encoder);

    s_key_raw = 1U;
    s_key_stable = 1U;
    s_key_change_ms = bsp_millis();
    s_key_press_ms = s_key_change_ms;
    s_key_long_done = 0U;

    s_cal_channel = 0U;
    s_cal_active = 0U;
    s_cal_backup_valid = 0U;
    s_cal_session_dirty = 0U;
    s_cal_exit_keep = 1U;
    s_param_seq_last = HID_AdcKeys_GetParamSeq();
    ui_cal_curve_reset();
    s_cal_sample_ms = bsp_millis();

    s_state = UI_STATE_MAIN;
    Encoder_SetHidOutput(1U);
}

void UI_Task(void)
{
    uint32_t now = bsp_millis();

    ui_key_scan(now);

    /* 主页面与熄屏状态只保留按键唤醒扫描，其余轮询仅在设置页运行 */
    if ((s_state != UI_STATE_MAIN) && (s_state != UI_STATE_SCREEN_OFF)) {
        ui_encoder_scan();
        ui_param_refresh();
        if (s_state == UI_STATE_CAL) {
            ui_cal_sample_task();
        }
    }
}

uint8_t UI_MainActive(void)
{
    return (s_state == UI_STATE_MAIN) ? 1U : 0U;
}
