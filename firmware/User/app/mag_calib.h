#ifndef MAG_CALIB_H
#define MAG_CALIB_H

#include <stdint.h>

#define MAG_CALIB_NUM_SLOTS       4U
#define MAG_CALIB_TRAVEL_MAX      4095U
#define MAG_CALIB_MIN_SPAN        80U
#define MAG_CALIB_ADC_RAIL_LO     100U
#define MAG_CALIB_ADC_RAIL_HI     3995U

/** 校准完成后建议的归一化触发/释放阈值（≈2.0mm / 1.5mm @ 3.5mm 满行程） */
#define MAG_CALIB_DEFAULT_PRESS   2340U
#define MAG_CALIB_DEFAULT_RELEASE 1755U

#define MAG_CALIB_FLAG_INVERTED   0x01U

/** Vendor IN cal_status 低 4 bit（自动校准 UI 阶段） */
#define MAG_CAL_REPORT_UI_IDLE           0U
#define MAG_CAL_REPORT_UI_WAIT_REST      1U
#define MAG_CAL_REPORT_UI_PRESS_BOTTOM   2U
#define MAG_CAL_REPORT_UI_RELEASE        3U
#define MAG_CAL_REPORT_UI_SUCCESS        4U
#define MAG_CAL_REPORT_ERR_FLAG          0x80U

typedef enum {
    MAG_CALIB_STATE_IDLE = 0,       /**< 未校准 / 已清除 */
    MAG_CALIB_STATE_ACTIVE,         /**< 手动校准：已 Start，等待采 rest */
    MAG_CALIB_STATE_REST_DONE,      /**< 手动校准：rest 已采，等待采 bottom */
    MAG_CALIB_STATE_VALID,          /**< 该槽校准有效，可参与 EmaToTravel */
} MagCalibState_t;

typedef enum {
    MAG_CALIB_OK = 0,
    MAG_CALIB_ERR_SLOT,
    MAG_CALIB_ERR_STATE,
    MAG_CALIB_ERR_SPAN,             /**< |bottom-rest| 过小 */
    MAG_CALIB_ERR_RAIL,             /**< 端点超出 ADC 有效范围 */
    MAG_CALIB_ERR_NO_REST,
    MAG_CALIB_ERR_AUTO_REST_TIMEOUT,
    MAG_CALIB_ERR_AUTO_BOTTOM_TIMEOUT,
} MagCalibStatus_t;

/** Vendor IN / Flash 共用的校准持久化字段 */
typedef struct {
    uint16_t cal_rest[MAG_CALIB_NUM_SLOTS];
    uint16_t cal_bottom[MAG_CALIB_NUM_SLOTS];
    uint8_t cal_valid_mask;
    uint8_t cal_flags[MAG_CALIB_NUM_SLOTS];
} MagCalibStored_t;

void MagCalib_Init(void);
void MagCalib_LoadFromStored(const MagCalibStored_t *p);
void MagCalib_GetStored(MagCalibStored_t *p);

uint8_t MagCalib_IsValid(uint8_t slot);
uint8_t MagCalib_IsCalibrating(uint8_t slot);
MagCalibState_t MagCalib_GetState(uint8_t slot);

uint16_t MagCalib_GetRest(uint8_t slot);
uint16_t MagCalib_GetBottom(uint8_t slot);
uint16_t MagCalib_GetSpan(uint8_t slot);

uint16_t MagCalib_EmaToTravel(uint8_t slot, uint16_t ema);
uint16_t MagCalib_GetMeasureValue(uint8_t slot, uint16_t ema, int16_t delta);

MagCalibStatus_t MagCalib_Start(uint8_t slot);
MagCalibStatus_t MagCalib_RequestCaptureRest(uint8_t slot);
MagCalibStatus_t MagCalib_RequestCaptureBottom(uint8_t slot);
void MagCalib_Process(void);
uint8_t MagCalib_IsCaptureBusy(void);

MagCalibStatus_t MagCalib_CaptureRest(uint8_t slot);
MagCalibStatus_t MagCalib_CaptureBottom(uint8_t slot);
void MagCalib_Clear(uint8_t slot);
void MagCalib_ClearAll(void);

/** 单键一次行程自动校准 */
MagCalibStatus_t MagCalib_AutoStart(uint8_t slot);
void MagCalib_AutoAbort(void);
uint8_t MagCalib_IsAutoActive(void);
uint8_t MagCalib_GetAutoActiveSlot(void);

void MagCalib_ApplyRestBaseline(void);

/** Vendor IN byte23 低 4 bit：UI 阶段或 MAG_CAL_REPORT_ERR_FLAG|错误码 */
uint8_t MagCalib_GetReportStatus(void);
uint8_t MagCalib_GetLastStatus(void);
uint8_t MagCalib_GetValidMask(void);

#endif
