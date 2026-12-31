#ifndef FW_UPDATE_H
#define FW_UPDATE_H

#include <stdint.h>

#define FW_UPDATE_TARGET_BASE       0x08000000UL
#define FW_UPDATE_MAX_BYTES         65536UL       /* 0x08000000..0x0800FFFF (64 KB) */
#define FW_UPDATE_MIN_BYTES         4096UL
#define FW_UPDATE_APP_TOTAL_PAGES   16U           /* 16 * 4 KB = 64 KB */

#define FW_OTA_MARKER_VERSION       1U
#define FW_OTA_MARKER_CHIP_TAG      0x0307U       /* CH32V307 */
#define FW_OTA_MARKER_MAX_KB        64U

/* 20 B 固件合法性标记（上位机与 MCU 双重校验，防止误刷旧固件或异构芯片固件） */
typedef struct __attribute__((packed)) {
    uint8_t  magic[8];      /* "O1C_OTA1" */
    uint16_t ota_ver;       /* >= 1 */
    uint16_t chip_tag;      /* 0x0307 (CH32V307) */
    uint16_t max_kb;        /* 64 */
    uint16_t flags;         /* 0 (保留) */
    uint32_t crc32;         /* IEEE CRC32 over bytes[0..15] */
} O1cOtaMarker_t;

_Static_assert(sizeof(O1cOtaMarker_t) == 20U, "O1cOtaMarker_t size");

void FwUpdate_Init(void);
void FwUpdate_Task(void);
uint8_t FwUpdate_IsUploading(void);

uint8_t FwUpdate_Begin(uint32_t fw_size, uint32_t fw_crc32, uint32_t target_base,
                       uint8_t session, uint8_t *out_start_page,
                       uint8_t *out_page_count);

uint8_t FwUpdate_WriteData(uint8_t session, uint32_t offset,
                           const uint8_t *data, uint16_t len,
                           uint32_t *out_next_offset, uint8_t *out_flushed);

uint8_t FwUpdate_Commit(uint8_t session, uint32_t fw_size, uint32_t fw_crc32,
                        uint8_t *out_page_count);

void FwUpdate_Abort(void);

#endif
