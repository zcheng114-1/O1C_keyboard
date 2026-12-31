/**
  ******************************************************************************
  * @file    mag_calib.c
  * @brief   磁轴两点校准实现
  *
  * 支持两种采集方式：
  *   1. 手动 FSM：上位机分步下发「开始 / 静止 / 触底」，固件异步过采样取 EMA 中值；
  *   2. 自动 FSM：用户一次行程（静止→按到底→松开），固件识别 rest/peak 端点。
  *
  * 校准结果将 EMA 线性映射到 travel_pos 0..4095（4095 = 3.5 mm），
  * 写入参数页后可消除各通道霍尔灵敏度差异。
  ******************************************************************************
  */
#include "mag_calib.h"

#include "bsp_clock.h"
#include "hid_adc_keys.h"
#include "key_filter.h"
#include "user_param_flash.h"

#include <string.h>

#define MAG_CAL_OVERSAMPLE_N  32U   /* 手动采集中每次捕获的样本数 */
#define MAG_CAL_SAMPLE_MS     2U    /* 手动采集样本间隔（阻塞式，仅调试/同步 API 用） */

/* ---------- 自动校准 FSM 参数 ---------- */
#define MAG_AUTO_HIST_LEN           16U   /* 环形缓冲长度，用于稳定度/趋势判断 */
#define MAG_AUTO_SAMPLE_MS          10U   /* 自动校准 tick 间隔（非阻塞） */
#define MAG_AUTO_STABLE_BAND        10U   /* EMA 稳定判定：缓冲 max-min 上限（ADC） */
#define MAG_AUTO_STABLE_TICKS       8U    /* 连续稳定窗口数（约 80 ms） */
#define MAG_AUTO_REST_TIMEOUT_MS    8000U
#define MAG_AUTO_BOTTOM_TIMEOUT_MS  15000U
#define MAG_AUTO_PEAK_HYST_MIN      24U   /* 触底回弹判定最小迟滞（ADC） */
#define MAG_AUTO_PLATEAU_BAND       12U   /* 峰值平台判定带宽 */
#define MAG_AUTO_PLATEAU_SAMPLES    5U
#define MAG_AUTO_PRESS_THRESH       20U   /* 相对 rest 的最小按压幅度，进入峰值跟踪 */

/** 逻辑 ADC 路 0..3，与 hid_adc_keys / key_filter 一致 */
static const uint8_t s_slot_adc[MAG_CALIB_NUM_SLOTS] = { 0U, 1U, 2U, 3U };

static uint16_t s_cal_rest[MAG_CALIB_NUM_SLOTS];
static uint16_t s_cal_bottom[MAG_CALIB_NUM_SLOTS];
static uint8_t s_cal_valid_mask;
static uint8_t s_cal_flags[MAG_CALIB_NUM_SLOTS];
static MagCalibState_t s_cal_state[MAG_CALIB_NUM_SLOTS];
static uint8_t s_last_status;

typedef enum {
    MAG_CAP_IDLE = 0,
    MAG_CAP_REST,
    MAG_CAP_BOTTOM,
} MagCapKind_t;

/** 手动异步过采样状态（由 MagCalib_Process 每 tick 推进，不阻塞 USB） */
static struct {
    uint8_t busy;
    uint8_t slot;
    MagCapKind_t kind;
    uint16_t samples[MAG_CAL_OVERSAMPLE_N];
    uint8_t count;
    uint32_t next_ms;
} s_cap;

typedef enum {
    MAG_AUTO_WAIT_REST = 0,   /* 等待键静止，采集 rest */
    MAG_AUTO_TRACK_PEAK,      /* 跟踪按压峰值，判定 bottom */
    MAG_AUTO_WAIT_RELEASE,    /* 等待回弹至 rest 附近，确认完成 */
} MagAutoPhase_t;

/** 单键一次行程自动校准运行时状态 */
static struct {
    uint8_t active;
    uint8_t slot;
    MagAutoPhase_t phase;
    uint8_t report_status;
    uint16_t hist[MAG_AUTO_HIST_LEN];
    uint8_t hist_count;
    uint8_t stable_ticks;
    uint16_t rest;
    uint16_t peak;
    uint8_t plateau_count;
    uint8_t press_started;
    uint32_t phase_start_ms;
    uint32_t next_sample_ms;
} s_auto;

static int16_t abs16(int16_t v)
{
    return (v < 0) ? (int16_t)(-v) : v;
}

static uint16_t clamp_u16(int32_t v, uint16_t lo, uint16_t hi)
{
    if (v < (int32_t)lo) {
        return lo;
    }
    if (v > (int32_t)hi) {
        return hi;
    }
    return (uint16_t)v;
}

static void sort_u16(uint16_t *a, unsigned n)
{
    unsigned i;
    unsigned j;

    for (i = 0U; i < n; i++) {
        for (j = i + 1U; j < n; j++) {
            if (a[j] < a[i]) {
                uint16_t t = a[i];
                a[i] = a[j];
                a[j] = t;
            }
        }
    }
}

static MagCalibStatus_t sample_ema_median(uint8_t slot, uint16_t *out_ema)
{
    uint16_t samples[MAG_CAL_OVERSAMPLE_N];
    unsigned i;

    if ((slot >= MAG_CALIB_NUM_SLOTS) || (s_slot_adc[slot] == 0xFFu) || (out_ema == NULL)) {
        return MAG_CALIB_ERR_SLOT;
    }

    for (i = 0U; i < MAG_CAL_OVERSAMPLE_N; i++) {
        samples[i] = key_filter_get(s_slot_adc[slot], NULL, NULL);
        if (i + 1U < MAG_CAL_OVERSAMPLE_N) {
            bsp_delay_ms(MAG_CAL_SAMPLE_MS);
        }
    }

    sort_u16(samples, MAG_CAL_OVERSAMPLE_N);
    *out_ema = samples[MAG_CAL_OVERSAMPLE_N / 2U];
    return MAG_CALIB_OK;
}

static void cap_reset(void)
{
    s_cap.busy = 0U;
    s_cap.count = 0U;
    s_cap.kind = MAG_CAP_IDLE;
}

static MagCalibStatus_t validate_endpoints(uint8_t slot, uint16_t rest, uint16_t bottom);
static void finalize_slot(uint8_t slot, uint16_t rest, uint16_t bottom);
static void cap_on_bottom_success(uint8_t slot);

static uint16_t median_u16(const uint16_t *a, unsigned n)
{
    uint16_t tmp[MAG_AUTO_HIST_LEN];
    unsigned i;

    if ((a == NULL) || (n == 0U)) {
        return 0U;
    }
    if (n > MAG_AUTO_HIST_LEN) {
        n = MAG_AUTO_HIST_LEN;
    }
    for (i = 0U; i < n; i++) {
        tmp[i] = a[i];
    }
    sort_u16(tmp, n);
    return tmp[n / 2U];
}

static uint16_t hist_span(const uint16_t *a, unsigned n)
{
    unsigned i;
    uint16_t lo;
    uint16_t hi;

    if ((a == NULL) || (n == 0U)) {
        return 0U;
    }
    lo = a[0];
    hi = a[0];
    for (i = 1U; i < n; i++) {
        if (a[i] < lo) {
            lo = a[i];
        }
        if (a[i] > hi) {
            hi = a[i];
        }
    }
    return (uint16_t)(hi - lo);
}

static void auto_reset(void)
{
    (void)memset(&s_auto, 0, sizeof(s_auto));
}

static void auto_set_report(uint8_t ui_status)
{
    s_auto.report_status = ui_status;
    s_last_status = ui_status;
}

static void auto_fail(MagCalibStatus_t err)
{
    uint8_t slot = s_auto.slot;

    s_last_status = (uint8_t)(MAG_CAL_REPORT_ERR_FLAG | (uint8_t)err);
    s_auto.report_status = s_last_status;
    if (slot < MAG_CALIB_NUM_SLOTS) {
        s_cal_valid_mask = (uint8_t)(s_cal_valid_mask & (uint8_t)~(1U << slot));
        s_cal_flags[slot] = 0U;
        s_cal_rest[slot] = 0U;
        s_cal_bottom[slot] = 0U;
        s_cal_state[slot] = MAG_CALIB_STATE_IDLE;
    }
    auto_reset();
}

static void auto_push_sample(uint16_t ema)
{
    unsigned i;

    if (s_auto.hist_count < MAG_AUTO_HIST_LEN) {
        s_auto.hist[s_auto.hist_count] = ema;
        s_auto.hist_count++;
        return;
    }

    for (i = 1U; i < MAG_AUTO_HIST_LEN; i++) {
        s_auto.hist[i - 1U] = s_auto.hist[i];
    }
    s_auto.hist[MAG_AUTO_HIST_LEN - 1U] = ema;
}

static uint16_t auto_dist_from_rest(uint16_t rest, uint16_t v)
{
    return (v > rest) ? (uint16_t)(v - rest) : (uint16_t)(rest - v);
}

static uint16_t auto_peak_hyst(uint16_t rest, uint16_t peak)
{
    uint16_t span = auto_dist_from_rest(rest, peak);
    uint16_t hyst = (uint16_t)((span * 3U) / 100U);

    if (hyst < MAG_AUTO_PEAK_HYST_MIN) {
        hyst = MAG_AUTO_PEAK_HYST_MIN;
    }
    return hyst;
}

static uint8_t auto_bottom_locked(uint16_t ema)
{
    uint16_t span;
    uint16_t hyst;
    uint16_t rebound;

    span = auto_dist_from_rest(s_auto.rest, s_auto.peak);
    if (span < (MAG_CALIB_MIN_SPAN / 2U)) {
        return 0U;
    }

    hyst = auto_peak_hyst(s_auto.rest, s_auto.peak);
    rebound = auto_dist_from_rest(s_auto.peak, ema);
    if (rebound >= hyst) {
        return 1U;
    }

    if (auto_dist_from_rest(s_auto.peak, ema) <= MAG_AUTO_PLATEAU_BAND) {
        s_auto.plateau_count++;
    } else {
        s_auto.plateau_count = 0U;
    }

    return (s_auto.plateau_count >= MAG_AUTO_PLATEAU_SAMPLES) ? 1U : 0U;
}

/**
 * @brief  自动校准单 tick：WaitRest → TrackPeak → WaitRelease
 * @note   由 MagCalib_Process 在主循环调用，不可在 USB 回调中阻塞
 */
static void auto_tick(void)
{
    uint32_t now = bsp_millis();
    uint8_t slot = s_auto.slot;
    uint16_t ema;
    uint16_t span;
    MagCalibStatus_t st;

    if (s_auto.active == 0U) {
        return;
    }
    if (slot >= MAG_CALIB_NUM_SLOTS) {
        auto_fail(MAG_CALIB_ERR_SLOT);
        return;
    }
    if ((int32_t)(now - s_auto.next_sample_ms) < 0) {
        return;
    }
    s_auto.next_sample_ms = now + MAG_AUTO_SAMPLE_MS;

    ema = key_filter_get(s_slot_adc[slot], NULL, NULL);
    auto_push_sample(ema);

    if (s_auto.phase == MAG_AUTO_WAIT_REST) {
        if ((now - s_auto.phase_start_ms) >= MAG_AUTO_REST_TIMEOUT_MS) {
            auto_fail(MAG_CALIB_ERR_AUTO_REST_TIMEOUT);
            return;
        }

        if (s_auto.hist_count >= MAG_AUTO_HIST_LEN) {
            if (hist_span(s_auto.hist, MAG_AUTO_HIST_LEN) <= MAG_AUTO_STABLE_BAND) {
                s_auto.stable_ticks++;
            } else {
                s_auto.stable_ticks = 0U;
            }
        }

        if (s_auto.stable_ticks >= MAG_AUTO_STABLE_TICKS) {
            s_auto.rest = median_u16(s_auto.hist, MAG_AUTO_HIST_LEN);
            if (s_auto.rest < MAG_CALIB_ADC_RAIL_LO || s_auto.rest > MAG_CALIB_ADC_RAIL_HI) {
                auto_fail(MAG_CALIB_ERR_RAIL);
                return;
            }
            s_cal_rest[slot] = s_auto.rest;
            s_cal_bottom[slot] = s_auto.rest;
            s_cal_state[slot] = MAG_CALIB_STATE_REST_DONE;
            key_filter_set_baseline(slot, s_auto.rest);
            s_auto.peak = s_auto.rest;
            s_auto.plateau_count = 0U;
            s_auto.press_started = 0U;
            s_auto.stable_ticks = 0U;
            s_auto.phase = MAG_AUTO_TRACK_PEAK;
            s_auto.phase_start_ms = now;
            auto_set_report(MAG_CAL_REPORT_UI_PRESS_BOTTOM);
        }
        return;
    }

    if (s_auto.phase == MAG_AUTO_TRACK_PEAK) {
        if ((now - s_auto.phase_start_ms) >= MAG_AUTO_BOTTOM_TIMEOUT_MS) {
            auto_fail(MAG_CALIB_ERR_AUTO_BOTTOM_TIMEOUT);
            return;
        }

        if (auto_dist_from_rest(s_auto.rest, ema) > auto_dist_from_rest(s_auto.rest, s_auto.peak)) {
            s_auto.peak = ema;
        }

        span = auto_dist_from_rest(s_auto.rest, s_auto.peak);
        if (s_auto.press_started == 0U) {
            if (span >= MAG_AUTO_PRESS_THRESH) {
                s_auto.press_started = 1U;
            }
        }

        if (s_auto.press_started != 0U && auto_bottom_locked(ema) != 0U) {
            st = validate_endpoints(slot, s_auto.rest, s_auto.peak);
            if (st != MAG_CALIB_OK) {
                auto_fail(st);
                return;
            }
            finalize_slot(slot, s_auto.rest, s_auto.peak);
            cap_on_bottom_success(slot);
            s_auto.stable_ticks = 0U;
            s_auto.phase = MAG_AUTO_WAIT_RELEASE;
            s_auto.phase_start_ms = now;
            auto_set_report(MAG_CAL_REPORT_UI_RELEASE);
        }
        return;
    }

    if (s_auto.phase == MAG_AUTO_WAIT_RELEASE) {
        if (auto_dist_from_rest(s_auto.rest, ema) <= MAG_AUTO_STABLE_BAND) {
            s_auto.stable_ticks++;
        } else {
            s_auto.stable_ticks = 0U;
        }

        if (s_auto.stable_ticks >= MAG_AUTO_STABLE_TICKS) {
            auto_set_report(MAG_CAL_REPORT_UI_SUCCESS);
            auto_reset();
        }
    }
}

static MagCalibStatus_t cap_begin(uint8_t slot, MagCapKind_t kind)
{
    if (slot >= MAG_CALIB_NUM_SLOTS) {
        return MAG_CALIB_ERR_SLOT;
    }
    if (s_cap.busy != 0U || s_auto.active != 0U) {
        return MAG_CALIB_ERR_STATE;
    }
    if (kind == MAG_CAP_REST) {
        if (s_cal_state[slot] != MAG_CALIB_STATE_ACTIVE) {
            return MAG_CALIB_ERR_STATE;
        }
    } else if (kind == MAG_CAP_BOTTOM) {
        if (s_cal_state[slot] != MAG_CALIB_STATE_REST_DONE) {
            return MAG_CALIB_ERR_NO_REST;
        }
    } else {
        return MAG_CALIB_ERR_STATE;
    }

    s_cap.busy = 1U;
    s_cap.slot = slot;
    s_cap.kind = kind;
    s_cap.count = 0U;
    s_cap.next_ms = bsp_millis();
    return MAG_CALIB_OK;
}

static MagCalibStatus_t cap_finish_median(uint16_t *out_ema)
{
    sort_u16(s_cap.samples, s_cap.count);
    *out_ema = s_cap.samples[s_cap.count / 2U];
    return MAG_CALIB_OK;
}

static void cap_on_bottom_success(uint8_t slot)
{
    key_filter_set_baseline(slot, MagCalib_GetRest(slot));
    HID_AdcKeys_SetSlotThreshold(slot, 1U, MAG_CALIB_DEFAULT_PRESS);
    HID_AdcKeys_SetSlotThreshold(slot, 0U, MAG_CALIB_DEFAULT_RELEASE);
    UserParam_MarkDirty();
}

static MagCalibStatus_t validate_endpoints(uint8_t slot, uint16_t rest, uint16_t bottom)
{
    uint16_t span;

    if (rest < MAG_CALIB_ADC_RAIL_LO || rest > MAG_CALIB_ADC_RAIL_HI) {
        return MAG_CALIB_ERR_RAIL;
    }
    if (bottom < MAG_CALIB_ADC_RAIL_LO || bottom > MAG_CALIB_ADC_RAIL_HI) {
        return MAG_CALIB_ERR_RAIL;
    }

    span = (rest > bottom) ? (uint16_t)(rest - bottom) : (uint16_t)(bottom - rest);
    if (span < MAG_CALIB_MIN_SPAN) {
        return MAG_CALIB_ERR_SPAN;
    }

    (void)slot;
    return MAG_CALIB_OK;
}

static void finalize_slot(uint8_t slot, uint16_t rest, uint16_t bottom)
{
    uint8_t flags = 0U;
    uint16_t lo = rest;
    uint16_t hi = bottom;

    if (bottom < rest) {
        flags |= MAG_CALIB_FLAG_INVERTED;
        lo = bottom;
        hi = rest;
    }

    s_cal_rest[slot] = lo;
    s_cal_bottom[slot] = hi;
    s_cal_flags[slot] = flags;
    s_cal_valid_mask = (uint8_t)(s_cal_valid_mask | (1U << slot));
    s_cal_state[slot] = MAG_CALIB_STATE_VALID;
}

void MagCalib_Init(void)
{
    unsigned i;

    for (i = 0U; i < MAG_CALIB_NUM_SLOTS; i++) {
        s_cal_rest[i] = 0U;
        s_cal_bottom[i] = 0U;
        s_cal_flags[i] = 0U;
        s_cal_state[i] = MAG_CALIB_STATE_IDLE;
    }
    s_cal_valid_mask = 0U;
    s_last_status = (uint8_t)MAG_CALIB_OK;
    cap_reset();
    auto_reset();
}

void MagCalib_LoadFromStored(const MagCalibStored_t *p)
{
    unsigned i;

    if (p == NULL) {
        return;
    }

    for (i = 0U; i < MAG_CALIB_NUM_SLOTS; i++) {
        s_cal_rest[i] = p->cal_rest[i];
        s_cal_bottom[i] = p->cal_bottom[i];
        s_cal_flags[i] = p->cal_flags[i];
        if ((p->cal_valid_mask & (1U << i)) != 0U) {
            if (validate_endpoints((uint8_t)i, s_cal_rest[i], s_cal_bottom[i]) == MAG_CALIB_OK) {
                s_cal_state[i] = MAG_CALIB_STATE_VALID;
            } else {
                s_cal_state[i] = MAG_CALIB_STATE_IDLE;
            }
        } else {
            s_cal_state[i] = MAG_CALIB_STATE_IDLE;
        }
    }
    s_cal_valid_mask = p->cal_valid_mask;
}

void MagCalib_GetStored(MagCalibStored_t *p)
{
    unsigned i;

    if (p == NULL) {
        return;
    }

    for (i = 0U; i < MAG_CALIB_NUM_SLOTS; i++) {
        p->cal_rest[i] = s_cal_rest[i];
        p->cal_bottom[i] = s_cal_bottom[i];
        p->cal_flags[i] = s_cal_flags[i];
    }
    p->cal_valid_mask = s_cal_valid_mask;
}

uint8_t MagCalib_IsValid(uint8_t slot)
{
    if (slot >= MAG_CALIB_NUM_SLOTS) {
        return 0U;
    }
    return ((s_cal_valid_mask & (1U << slot)) != 0U) ? 1U : 0U;
}

uint8_t MagCalib_IsCalibrating(uint8_t slot)
{
    if (slot >= MAG_CALIB_NUM_SLOTS) {
        return 0U;
    }
    if (s_cap.busy != 0U && s_cap.slot == slot) {
        return 1U;
    }
    if (s_auto.active != 0U && s_auto.slot == slot) {
        return 1U;
    }
    return (s_cal_state[slot] == MAG_CALIB_STATE_ACTIVE ||
            s_cal_state[slot] == MAG_CALIB_STATE_REST_DONE) ? 1U : 0U;
}

uint8_t MagCalib_IsCaptureBusy(void)
{
    return s_cap.busy;
}

MagCalibState_t MagCalib_GetState(uint8_t slot)
{
    if (slot >= MAG_CALIB_NUM_SLOTS) {
        return MAG_CALIB_STATE_IDLE;
    }
    return s_cal_state[slot];
}

uint16_t MagCalib_GetRest(uint8_t slot)
{
    if (slot >= MAG_CALIB_NUM_SLOTS) {
        return 0U;
    }
    return s_cal_rest[slot];
}

uint16_t MagCalib_GetBottom(uint8_t slot)
{
    if (slot >= MAG_CALIB_NUM_SLOTS) {
        return 0U;
    }
    return s_cal_bottom[slot];
}

uint16_t MagCalib_GetSpan(uint8_t slot)
{
    if (slot >= MAG_CALIB_NUM_SLOTS) {
        return 0U;
    }
    if (s_cal_bottom[slot] >= s_cal_rest[slot]) {
        return (uint16_t)(s_cal_bottom[slot] - s_cal_rest[slot]);
    }
    return (uint16_t)(s_cal_rest[slot] - s_cal_bottom[slot]);
}

/**
 * @brief  将 EMA 映射为归一化行程（已校准槽）
 * @note   rest→0，bottom→4095；支持 MAG_CALIB_FLAG_INVERTED 反向霍尔
 */
uint16_t MagCalib_EmaToTravel(uint8_t slot, uint16_t ema)
{
    int32_t num;
    int32_t den;
    int32_t pos;

    if ((slot >= MAG_CALIB_NUM_SLOTS) || !MagCalib_IsValid(slot)) {
        return 0U;
    }

    num = (int32_t)((int32_t)ema - (int32_t)s_cal_rest[slot]) * (int32_t)MAG_CALIB_TRAVEL_MAX;
    den = (int32_t)s_cal_bottom[slot] - (int32_t)s_cal_rest[slot];
    if (den == 0) {
        return 0U;
    }

    pos = num / den;
    return clamp_u16(pos, 0U, MAG_CALIB_TRAVEL_MAX);
}

/**
 * @brief  供 HID 触发与 Vendor IN 使用的统一测量值
 * @retval 已校准：travel_pos；未校准：|delta|
 */
uint16_t MagCalib_GetMeasureValue(uint8_t slot, uint16_t ema, int16_t delta)
{
    if (MagCalib_IsValid(slot)) {
        return MagCalib_EmaToTravel(slot, ema);
    }
    return (uint16_t)abs16(delta);
}

MagCalibStatus_t MagCalib_Start(uint8_t slot)
{
    if (slot >= MAG_CALIB_NUM_SLOTS) {
        s_last_status = (uint8_t)MAG_CALIB_ERR_SLOT;
        return MAG_CALIB_ERR_SLOT;
    }
    if (s_auto.active != 0U) {
        MagCalib_AutoAbort();
    }

    s_cal_valid_mask = (uint8_t)(s_cal_valid_mask & (uint8_t)~(1U << slot));
    s_cal_flags[slot] = 0U;
    s_cal_state[slot] = MAG_CALIB_STATE_ACTIVE;
    s_last_status = (uint8_t)MAG_CALIB_OK;
    return MAG_CALIB_OK;
}

MagCalibStatus_t MagCalib_RequestCaptureRest(uint8_t slot)
{
    MagCalibStatus_t st = cap_begin(slot, MAG_CAP_REST);

    if (st == MAG_CALIB_OK) {
        s_last_status = (uint8_t)MAG_CALIB_OK;
    } else {
        s_last_status = (uint8_t)st;
    }
    return st;
}

MagCalibStatus_t MagCalib_RequestCaptureBottom(uint8_t slot)
{
    MagCalibStatus_t st = cap_begin(slot, MAG_CAP_BOTTOM);

    if (st == MAG_CALIB_OK) {
        s_last_status = (uint8_t)MAG_CALIB_OK;
    } else {
        s_last_status = (uint8_t)st;
    }
    return st;
}

/**
 * @brief  校准主循环入口：优先自动 FSM，其次手动异步过采样
 */
void MagCalib_Process(void)
{
    uint16_t ema;
    MagCalibStatus_t st;
    uint8_t slot;

    if (s_auto.active != 0U) {
        auto_tick();
        return;
    }

    if (s_cap.busy == 0U) {
        return;
    }

    if ((int32_t)(bsp_millis() - s_cap.next_ms) < 0) {
        return;
    }

    slot = s_cap.slot;
    if (slot >= MAG_CALIB_NUM_SLOTS) {
        cap_reset();
        s_last_status = (uint8_t)MAG_CALIB_ERR_SLOT;
        return;
    }

    s_cap.samples[s_cap.count] = key_filter_get(s_slot_adc[slot], NULL, NULL);
    s_cap.count++;
    if (s_cap.count < MAG_CAL_OVERSAMPLE_N) {
        s_cap.next_ms = bsp_millis() + MAG_CAL_SAMPLE_MS;
        return;
    }

    st = cap_finish_median(&ema);
    if (st != MAG_CALIB_OK) {
        s_last_status = (uint8_t)st;
        cap_reset();
        return;
    }

    if (s_cap.kind == MAG_CAP_REST) {
        if (ema < MAG_CALIB_ADC_RAIL_LO || ema > MAG_CALIB_ADC_RAIL_HI) {
            s_last_status = (uint8_t)MAG_CALIB_ERR_RAIL;
            cap_reset();
            return;
        }
        s_cal_rest[slot] = ema;
        s_cal_bottom[slot] = ema;
        s_cal_state[slot] = MAG_CALIB_STATE_REST_DONE;
        key_filter_set_baseline(slot, ema);
        s_last_status = (uint8_t)MAG_CALIB_OK;
    } else {
        st = validate_endpoints(slot, s_cal_rest[slot], ema);
        if (st != MAG_CALIB_OK) {
            s_last_status = (uint8_t)st;
            cap_reset();
            return;
        }
        finalize_slot(slot, s_cal_rest[slot], ema);
        cap_on_bottom_success(slot);
        s_last_status = (uint8_t)MAG_CALIB_OK;
    }

    cap_reset();
}

MagCalibStatus_t MagCalib_CaptureRest(uint8_t slot)
{
    uint16_t ema;
    MagCalibStatus_t st;

    if (slot >= MAG_CALIB_NUM_SLOTS) {
        s_last_status = (uint8_t)MAG_CALIB_ERR_SLOT;
        return MAG_CALIB_ERR_SLOT;
    }
    if (s_cal_state[slot] != MAG_CALIB_STATE_ACTIVE) {
        s_last_status = (uint8_t)MAG_CALIB_ERR_STATE;
        return MAG_CALIB_ERR_STATE;
    }

    st = sample_ema_median(slot, &ema);
    if (st != MAG_CALIB_OK) {
        s_last_status = (uint8_t)st;
        return st;
    }
    if (ema < MAG_CALIB_ADC_RAIL_LO || ema > MAG_CALIB_ADC_RAIL_HI) {
        s_last_status = (uint8_t)MAG_CALIB_ERR_RAIL;
        return MAG_CALIB_ERR_RAIL;
    }

    s_cal_rest[slot] = ema;
    s_cal_bottom[slot] = ema;
    s_cal_state[slot] = MAG_CALIB_STATE_REST_DONE;
    s_last_status = (uint8_t)MAG_CALIB_OK;
    return MAG_CALIB_OK;
}

MagCalibStatus_t MagCalib_CaptureBottom(uint8_t slot)
{
    uint16_t ema;
    MagCalibStatus_t st;

    if (slot >= MAG_CALIB_NUM_SLOTS) {
        s_last_status = (uint8_t)MAG_CALIB_ERR_SLOT;
        return MAG_CALIB_ERR_SLOT;
    }
    if (s_cal_state[slot] != MAG_CALIB_STATE_REST_DONE) {
        s_last_status = (uint8_t)MAG_CALIB_ERR_NO_REST;
        return MAG_CALIB_ERR_NO_REST;
    }

    st = sample_ema_median(slot, &ema);
    if (st != MAG_CALIB_OK) {
        s_last_status = (uint8_t)st;
        return st;
    }

    st = validate_endpoints(slot, s_cal_rest[slot], ema);
    if (st != MAG_CALIB_OK) {
        s_last_status = (uint8_t)st;
        return st;
    }

    finalize_slot(slot, s_cal_rest[slot], ema);
    s_last_status = (uint8_t)MAG_CALIB_OK;
    return MAG_CALIB_OK;
}

void MagCalib_Clear(uint8_t slot)
{
    if (slot >= MAG_CALIB_NUM_SLOTS) {
        return;
    }

    if (s_auto.active != 0U && s_auto.slot == slot) {
        auto_reset();
    }

    if (s_cap.busy != 0U && s_cap.slot == slot) {
        cap_reset();
    }

    s_cal_valid_mask = (uint8_t)(s_cal_valid_mask & (uint8_t)~(1U << slot));
    s_cal_flags[slot] = 0U;
    s_cal_rest[slot] = 0U;
    s_cal_bottom[slot] = 0U;
    s_cal_state[slot] = MAG_CALIB_STATE_IDLE;
    s_last_status = (uint8_t)MAG_CALIB_OK;
}

void MagCalib_ClearAll(void)
{
    cap_reset();
    auto_reset();
    {
        unsigned i;

        for (i = 0U; i < MAG_CALIB_NUM_SLOTS; i++) {
            MagCalib_Clear((uint8_t)i);
        }
    }
}

void MagCalib_ApplyRestBaseline(void)
{
    unsigned i;

    for (i = 0U; i < MAG_CALIB_NUM_SLOTS; i++) {
        if (MagCalib_IsValid((uint8_t)i)) {
            key_filter_set_baseline((uint8_t)i, s_cal_rest[i]);
        }
    }
}

MagCalibStatus_t MagCalib_AutoStart(uint8_t slot)
{
    if (slot >= MAG_CALIB_NUM_SLOTS) {
        s_last_status = (uint8_t)MAG_CALIB_ERR_SLOT;
        return MAG_CALIB_ERR_SLOT;
    }
    if (s_cap.busy != 0U || s_auto.active != 0U) {
        s_last_status = (uint8_t)MAG_CALIB_ERR_STATE;
        return MAG_CALIB_ERR_STATE;
    }

    auto_reset();
    s_cal_valid_mask = (uint8_t)(s_cal_valid_mask & (uint8_t)~(1U << slot));
    s_cal_flags[slot] = 0U;
    s_cal_rest[slot] = 0U;
    s_cal_bottom[slot] = 0U;
    s_cal_state[slot] = MAG_CALIB_STATE_ACTIVE;

    s_auto.active = 1U;
    s_auto.slot = slot;
    s_auto.phase = MAG_AUTO_WAIT_REST;
    s_auto.phase_start_ms = bsp_millis();
    s_auto.next_sample_ms = s_auto.phase_start_ms;
    auto_set_report(MAG_CAL_REPORT_UI_WAIT_REST);
    return MAG_CALIB_OK;
}

void MagCalib_AutoAbort(void)
{
    uint8_t slot;

    if (s_auto.active == 0U) {
        return;
    }

    slot = s_auto.slot;
    if (slot < MAG_CALIB_NUM_SLOTS) {
        s_cal_valid_mask = (uint8_t)(s_cal_valid_mask & (uint8_t)~(1U << slot));
        s_cal_flags[slot] = 0U;
        s_cal_rest[slot] = 0U;
        s_cal_bottom[slot] = 0U;
        s_cal_state[slot] = MAG_CALIB_STATE_IDLE;
    }
    s_last_status = (uint8_t)MAG_CALIB_OK;
    auto_reset();
}

uint8_t MagCalib_IsAutoActive(void)
{
    return s_auto.active;
}

uint8_t MagCalib_GetAutoActiveSlot(void)
{
    if (s_auto.active == 0U) {
        return 0xFFu;
    }
    return s_auto.slot;
}

uint8_t MagCalib_GetReportStatus(void)
{
    if (s_auto.active != 0U) {
        return s_auto.report_status;
    }
    return s_last_status;
}

uint8_t MagCalib_GetLastStatus(void)
{
    return s_last_status;
}

uint8_t MagCalib_GetValidMask(void)
{
    return s_cal_valid_mask;
}
