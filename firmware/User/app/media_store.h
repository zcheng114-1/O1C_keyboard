#ifndef MEDIA_STORE_H
#define MEDIA_STORE_H

#include <stdint.h>

#define MEDIA_ASSET_MAGIC0      'M'
#define MEDIA_ASSET_MAGIC1      'E'
#define MEDIA_ASSET_MAGIC2      'D'
#define MEDIA_ASSET_MAGIC3      '1'
#define MEDIA_ASSET_VERSION     1U

#define MEDIA_ASSET_TYPE_IMAGE  1U
#define MEDIA_ASSET_TYPE_GIF    2U

#define MEDIA_FRAME_WIDTH       128U
#define MEDIA_FRAME_HEIGHT      32U
#define MEDIA_FRAME_BYTES       512U

#define MEDIA_FRAME_FLAG_DELTA  0x0001U
#define MEDIA_FRAME_FLAG_RAW    0x0002U

#define MEDIA_MAX_ASSETS        32U
#define MEDIA_LABEL_LEN         8U

/* 错误码（与 vendor_out_cmd.c 的 MD_ERR_* 对齐） */
#define MEDIA_OK                0U
#define MEDIA_ERR_BAD_LEN       2U
#define MEDIA_ERR_NO_SPACE      5U
#define MEDIA_ERR_BAD_STATE     6U
#define MEDIA_ERR_BAD_OFFSET    7U
#define MEDIA_ERR_BAD_ASSET     8U
#define MEDIA_ERR_FLASH         9U
#define MEDIA_ERR_NOT_FOUND     10U
#define MEDIA_ERR_DIR_FULL      11U

typedef struct __attribute__((packed)) {
    uint8_t  magic[4];
    uint8_t  version;
    uint8_t  type;
    uint8_t  width;
    uint8_t  height;
    uint16_t frame_count;
    uint16_t loop_count;
    uint32_t frame_table_offset;
    uint32_t data_offset;
    uint32_t asset_bytes;
    uint16_t flags;
    char     label[MEDIA_LABEL_LEN];
    uint16_t reserved;
    uint32_t crc32;             /* IEEE CRC32 over bytes[0..35] || bytes[40..asset_bytes-1] */
} MediaAssetHeader_t;

typedef struct __attribute__((packed)) {
    uint32_t data_offset;
    uint16_t data_len;
    uint16_t delay_ms;
    uint16_t flags;
    uint32_t decoded_crc32;
    uint16_t reserved;
} MediaFrameEntry_t;

typedef struct __attribute__((packed)) {
    uint8_t  valid;
    uint8_t  id;
    uint8_t  type;
    uint8_t  start_page;
    uint8_t  page_count;
    uint8_t  reserved;
    uint16_t frame_count;
    uint16_t loop_count;
    uint16_t reserved2;
    uint32_t asset_bytes;
    uint32_t crc32;
    char     label[MEDIA_LABEL_LEN];
} MediaAssetEntry_t;

_Static_assert(sizeof(MediaAssetHeader_t) == 40U, "MediaAssetHeader_t size");
_Static_assert(sizeof(MediaFrameEntry_t) == 16U, "MediaFrameEntry_t size");
_Static_assert(sizeof(MediaAssetEntry_t) == 28U, "MediaAssetEntry_t size");

void MediaStore_Init(void);
void MediaStore_Task(void);

/* 空间与目录查询 */
void MediaStore_GetSpace(uint8_t *out_free_pages, uint8_t *out_max_contig);
uint8_t MediaStore_GetValidCount(void);
const MediaAssetEntry_t *MediaStore_GetValidAt(uint8_t idx);
const MediaAssetEntry_t *MediaStore_FindById(uint8_t id);
const uint8_t *MediaStore_GetAssetPtr(const MediaAssetEntry_t *entry);

uint8_t MediaStore_GetSelectedId(void);
uint8_t MediaStore_GetAutoplay(void);
uint8_t MediaStore_IsUploading(void);

/* 仅当值确实变化时写 A/B 目录页 */
uint8_t MediaStore_SetConfig(uint8_t selected_id, uint8_t autoplay);
uint8_t MediaStore_DeleteById(uint8_t id);

/* 上传会话 */
uint8_t MediaStore_BeginStore(uint8_t id, uint8_t type, uint32_t asset_bytes,
                              uint32_t crc32, uint8_t session,
                              uint8_t *out_start_page, uint8_t *out_page_count,
                              uint8_t *out_free_pages, uint8_t *out_max_contig);
uint8_t MediaStore_WriteData(uint8_t session, uint32_t offset,
                             const uint8_t *data, uint16_t len,
                             uint32_t *out_next_offset, uint8_t *out_flushed);
uint8_t MediaStore_CommitStore(uint8_t session, uint32_t asset_bytes,
                               uint8_t *out_id, uint8_t *out_page_count,
                               uint16_t *out_frame_count);
void MediaStore_AbortStore(void);

/* 固件 OTA 暂存辅助：复用空闲高位连续页与 4 KB 暂存缓冲 */
uint8_t MediaStore_FindHighFreeRange(uint8_t need_pages, uint8_t *out_start);
uint8_t *MediaStore_GetStageBuf(void);

#endif
