#ifndef USER_PARAM_FLASH_H
#define USER_PARAM_FLASH_H

#include <stdint.h>

/** 上电读取参数页并应用到 hid_adc_keys；无效则保持 Init 默认值 */
void UserParam_LoadAndApply(void);

/**
 * @brief  将当前 RAM 参数写入参数页（擦 4 KB 页后整体写入）
 * @return 0 成功，非 0 失败
 */
uint8_t UserParam_SaveNow(void);

/** 参数变更后标记需保存（不写 Flash，由主循环 UserParam_Process 防抖写入） */
void UserParam_MarkDirty(void);

/** 主循环周期调用：防抖到期后写 Flash */
void UserParam_Process(void);

/** 公共 IEEE CRC32（供参数页与媒体模块复用） */
uint32_t UserParam_Crc32Update(uint32_t crc, const uint8_t *data, uint32_t len);
uint32_t UserParam_Crc32(const uint8_t *data, uint32_t len);

#endif
