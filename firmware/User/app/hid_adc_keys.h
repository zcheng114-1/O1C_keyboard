#ifndef HID_ADC_KEYS_H
#define HID_ADC_KEYS_H

#include <stdint.h>

void HID_AdcKeys_Init(void);
void HID_AdcKeys_Process(void);
void HID_AdcKeys_GetVendorDeltas(int16_t out_delta[4]);
void HID_AdcKeys_GetVendorFilterEma(uint16_t out_ema[4]);
void HID_AdcKeys_GetVendorTravel(uint16_t out_travel[4]);
void HID_AdcKeys_GetVendorKeys(uint8_t out_keys[4]);
uint8_t HID_AdcKeys_IsSlotCalibrating(uint8_t slot);
void HID_AdcKeys_SetSlotThreshold(uint8_t slot, uint8_t is_press, uint16_t value);
uint16_t HID_AdcKeys_GetSlotThreshold(uint8_t slot, uint8_t is_press);
void HID_AdcKeys_SetSlotUsage(uint8_t slot, uint8_t usage);
uint8_t HID_AdcKeys_GetSlotUsage(uint8_t slot);
void HID_AdcKeys_SetRtEnabled(uint8_t enabled);
uint8_t HID_AdcKeys_GetRtEnabled(void);
void HID_AdcKeys_SetRtSensitivity(uint8_t slot, uint16_t delta);
void HID_AdcKeys_SetRtReleaseDelta(uint8_t slot, uint16_t delta);
uint16_t HID_AdcKeys_GetRtReleaseDelta(uint8_t slot);
void HID_AdcKeys_SetRtPressDelta(uint8_t slot, uint16_t delta);
uint16_t HID_AdcKeys_GetRtPressDelta(uint8_t slot);

/* 参数变更序号：上位机或校准修改参数后递增，供 UI 立即刷新 */
uint32_t HID_AdcKeys_GetParamSeq(void);

#endif
