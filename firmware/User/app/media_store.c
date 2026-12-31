#include "media_store.h"
#include "fw_update.h"

#include "board.h"
#include "bsp_clock.h"
#include "bsp_flash.h"
#include "bsp_iwdg.h"
#include "usbd_comp_kbd_comm.h"
#include "user_param_flash.h"

#include <string.h>

#define MEDIA_DIR_MAGIC         0x31444D4FUL /* "OMD1" */
#define MEDIA_DIR_VERSION       1U
#define MEDIA_DIR_FLAG_AUTOPLAY 0x0001U
#define MEDIA_BITMAP_BYTES      6U           /* 48 bits >= 45 pages */
#define MEDIA_UPLOAD_TIMEOUT_MS 5000U

typedef struct __attribute__((packed)) {
    uint32_t magic;
    uint16_t version;
    uint16_t flags;
    uint32_t generation;
    uint8_t  selected_id;
    uint8_t  asset_count;
    uint16_t reserved;
    uint8_t  page_bitmap[MEDIA_BITMAP_BYTES];
    uint16_t reserved2;
    MediaAssetEntry_t entries[MEDIA_MAX_ASSETS];
    uint32_t crc32;
} MediaDir_t;

_Static_assert(sizeof(MediaDir_t) == (24U + MEDIA_MAX_ASSETS * sizeof(MediaAssetEntry_t) + 4U),
               "MediaDir_t size");
_Static_assert(sizeof(MediaDir_t) <= BOARD_MEDIA_PAGE_SIZE, "MediaDir_t fits in 4KB");

#define MEDIA_DIR_CRC_BYTES (sizeof(MediaDir_t) - 4U)

static MediaDir_t s_dir;
static uint8_t s_active_slot; /* 0 = DIR_A, 1 = DIR_B */
static uint8_t s_stage_buf[BOARD_MEDIA_PAGE_SIZE] __attribute__((aligned(4)));

/* 上传会话状态 */
static uint8_t  s_rx_active;
static uint8_t  s_rx_session;
static uint8_t  s_rx_id;
static uint8_t  s_rx_type;
static uint8_t  s_rx_start_page;
static uint8_t  s_rx_page_count;
static uint8_t  s_rx_cur_page_idx;
static uint16_t s_rx_stage_pos;
static uint32_t s_rx_total_bytes;
static uint32_t s_rx_offset;
static uint32_t s_rx_expected_crc;
static uint32_t s_rx_last_ms;
static uint8_t  s_rx_prev_stream_en;

static uint32_t page_addr(uint8_t page_idx)
{
    return BOARD_MEDIA_DATA_ADDRESS + ((uint32_t)page_idx * BOARD_MEDIA_PAGE_SIZE);
}

static uint8_t bm_get(uint8_t page)
{
    return (uint8_t)((s_dir.page_bitmap[page >> 3] >> (page & 7U)) & 1U);
}

static void bm_set(uint8_t page, uint8_t used)
{
    if (used != 0U) {
        s_dir.page_bitmap[page >> 3] |= (uint8_t)(1U << (page & 7U));
    } else {
        s_dir.page_bitmap[page >> 3] &= (uint8_t)~(1U << (page & 7U));
    }
}

static void bm_set_range(uint8_t start_page, uint8_t count, uint8_t used)
{
    uint8_t i;

    for (i = 0U; i < count; i++) {
        uint8_t p = (uint8_t)(start_page + i);
        if (p < BOARD_MEDIA_PAGE_COUNT) {
            bm_set(p, used);
        }
    }
}

static uint8_t find_contiguous_free(uint8_t need_pages, uint8_t *out_start)
{
    uint8_t p;
    uint8_t run = 0U;
    uint8_t run_start = 0U;

    for (p = 0U; p < BOARD_MEDIA_PAGE_COUNT; p++) {
        if (bm_get(p) == 0U) {
            if (run == 0U) {
                run_start = p;
            }
            run++;
            if (run >= need_pages) {
                *out_start = run_start;
                return 1U;
            }
        } else {
            run = 0U;
        }
    }
    return 0U;
}

uint8_t MediaStore_FindHighFreeRange(uint8_t need_pages, uint8_t *out_start)
{
    int16_t p;
    uint8_t run = 0U;

    if (need_pages == 0U || need_pages > BOARD_MEDIA_PAGE_COUNT || out_start == 0) {
        return 0U;
    }
    for (p = (int16_t)BOARD_MEDIA_PAGE_COUNT - 1; p >= 0; p--) {
        if (bm_get((uint8_t)p) == 0U) {
            run++;
            if (run >= need_pages) {
                *out_start = (uint8_t)p;
                return 1U;
            }
        } else {
            run = 0U;
        }
    }
    return 0U;
}

uint8_t *MediaStore_GetStageBuf(void)
{
    return s_stage_buf;
}

static void recalc_count(void)
{
    uint8_t i;
    uint8_t cnt = 0U;

    for (i = 0U; i < MEDIA_MAX_ASSETS; i++) {
        if (s_dir.entries[i].valid != 0U) {
            cnt++;
        }
    }
    s_dir.asset_count = cnt;
}

static uint8_t dir_valid(const MediaDir_t *d)
{
    if (d->magic != MEDIA_DIR_MAGIC) return 0U;
    if (d->version != MEDIA_DIR_VERSION) return 0U;
    if (UserParam_Crc32((const uint8_t *)d, MEDIA_DIR_CRC_BYTES) != d->crc32) return 0U;
    return 1U;
}

static uint8_t dir_commit(void)
{
    uint8_t next_slot = (s_active_slot == 0U) ? 1U : 0U;
    uint32_t addr = (next_slot == 0U) ? BOARD_MEDIA_DIR_A_ADDRESS : BOARD_MEDIA_DIR_B_ADDRESS;
    const MediaDir_t *rb = (const MediaDir_t *)addr;

    recalc_count();
    s_dir.magic = MEDIA_DIR_MAGIC;
    s_dir.version = MEDIA_DIR_VERSION;
    s_dir.generation++;
    s_dir.crc32 = UserParam_Crc32((const uint8_t *)&s_dir, MEDIA_DIR_CRC_BYTES);

    bsp_iwdg_feed();
    if (bsp_flash_write_page(addr, &s_dir, sizeof(s_dir)) != 0U) {
        bsp_iwdg_feed();
        return MEDIA_ERR_FLASH;
    }
    bsp_iwdg_feed();

    if (dir_valid(rb) == 0U || rb->generation != s_dir.generation) {
        return MEDIA_ERR_FLASH;
    }

    s_active_slot = next_slot;
    return MEDIA_OK;
}

static void dir_reset_empty(void)
{
    memset(&s_dir, 0, sizeof(s_dir));
    s_dir.magic = MEDIA_DIR_MAGIC;
    s_dir.version = MEDIA_DIR_VERSION;
    s_active_slot = 0U;
}

static uint8_t flash_flush_stage_page(uint8_t page_idx)
{
    uint32_t addr = page_addr(page_idx);

    bsp_iwdg_feed();
    if (bsp_flash_write_page(addr, s_stage_buf, BOARD_MEDIA_PAGE_SIZE) != 0U) {
        bsp_iwdg_feed();
        return MEDIA_ERR_FLASH;
    }
    bsp_iwdg_feed();

    if (memcmp((const void *)addr, s_stage_buf, BOARD_MEDIA_PAGE_SIZE) != 0) {
        return MEDIA_ERR_FLASH;
    }
    return MEDIA_OK;
}

static uint8_t validate_asset_in_flash(const uint8_t *base, uint32_t total_bytes,
                                       uint32_t expected_crc,
                                       MediaAssetHeader_t *out_hdr)
{
    MediaAssetHeader_t hdr;
    uint32_t crc;
    uint32_t table_end;
    uint16_t i;

    if (total_bytes < sizeof(MediaAssetHeader_t)) {
        return MEDIA_ERR_BAD_ASSET;
    }

    memcpy(&hdr, base, sizeof(hdr));
    if (hdr.magic[0] != MEDIA_ASSET_MAGIC0 ||
        hdr.magic[1] != MEDIA_ASSET_MAGIC1 ||
        hdr.magic[2] != MEDIA_ASSET_MAGIC2 ||
        hdr.magic[3] != MEDIA_ASSET_MAGIC3) {
        return MEDIA_ERR_BAD_ASSET;
    }
    if (hdr.version != MEDIA_ASSET_VERSION) {
        return MEDIA_ERR_BAD_ASSET;
    }
    if (hdr.type != MEDIA_ASSET_TYPE_IMAGE && hdr.type != MEDIA_ASSET_TYPE_GIF) {
        return MEDIA_ERR_BAD_ASSET;
    }
    if (hdr.width != MEDIA_FRAME_WIDTH || hdr.height != MEDIA_FRAME_HEIGHT) {
        return MEDIA_ERR_BAD_ASSET;
    }
    if (hdr.frame_count == 0U) {
        return MEDIA_ERR_BAD_ASSET;
    }
    if (hdr.asset_bytes != total_bytes) {
        return MEDIA_ERR_BAD_ASSET;
    }
    if (hdr.crc32 != expected_crc) {
        return MEDIA_ERR_BAD_ASSET;
    }

    /* 校验帧表边界 */
    if (hdr.frame_table_offset < sizeof(MediaAssetHeader_t) ||
        hdr.frame_table_offset > total_bytes) {
        return MEDIA_ERR_BAD_ASSET;
    }
    {
        uint32_t table_bytes = (uint32_t)hdr.frame_count * sizeof(MediaFrameEntry_t);
        if (table_bytes > (total_bytes - hdr.frame_table_offset)) {
            return MEDIA_ERR_BAD_ASSET;
        }
        table_end = hdr.frame_table_offset + table_bytes;
    }
    if (hdr.data_offset < table_end || hdr.data_offset > total_bytes) {
        return MEDIA_ERR_BAD_ASSET;
    }

    /* 校验资源整体 IEEE CRC32（跳过 crc32 字段自身 bytes[36..39]） */
    crc = UserParam_Crc32Update(0xFFFFFFFFU, base, 36U);
    if (total_bytes > 40U) {
        crc = UserParam_Crc32Update(crc, base + 40U, total_bytes - 40U);
    }
    crc = ~crc;
    if (crc != expected_crc) {
        return MEDIA_ERR_BAD_ASSET;
    }

    /* 校验每一帧偏移/长度不越界且首帧不是 delta */
    for (i = 0U; i < hdr.frame_count; i++) {
        MediaFrameEntry_t fe;

        memcpy(&fe, base + hdr.frame_table_offset + ((uint32_t)i * sizeof(fe)), sizeof(fe));
        if (fe.data_len == 0U || fe.data_len > 640U) {
            return MEDIA_ERR_BAD_ASSET;
        }
        if (fe.data_offset < hdr.data_offset || fe.data_offset > total_bytes) {
            return MEDIA_ERR_BAD_ASSET;
        }
        if ((uint32_t)fe.data_len > (total_bytes - fe.data_offset)) {
            return MEDIA_ERR_BAD_ASSET;
        }
        if (i == 0U && (fe.flags & MEDIA_FRAME_FLAG_DELTA) != 0U) {
            return MEDIA_ERR_BAD_ASSET;
        }
        if ((fe.flags & MEDIA_FRAME_FLAG_RAW) != 0U && fe.data_len != MEDIA_FRAME_BYTES) {
            return MEDIA_ERR_BAD_ASSET;
        }
    }

    *out_hdr = hdr;
    return MEDIA_OK;
}

static void end_upload_session(void)
{
    if (s_rx_active != 0U) {
        s_rx_active = 0U;
        usbd_comp_set_sensor_stream_enabled(s_rx_prev_stream_en);
    }
}

void MediaStore_Init(void)
{
    const MediaDir_t *a = (const MediaDir_t *)BOARD_MEDIA_DIR_A_ADDRESS;
    const MediaDir_t *b = (const MediaDir_t *)BOARD_MEDIA_DIR_B_ADDRESS;
    uint8_t va = dir_valid(a);
    uint8_t vb = dir_valid(b);

    s_rx_active = 0U;

    if (va != 0U && vb != 0U) {
        if ((int32_t)(a->generation - b->generation) >= 0) {
            memcpy(&s_dir, a, sizeof(s_dir));
            s_active_slot = 0U;
        } else {
            memcpy(&s_dir, b, sizeof(s_dir));
            s_active_slot = 1U;
        }
    } else if (va != 0U) {
        memcpy(&s_dir, a, sizeof(s_dir));
        s_active_slot = 0U;
    } else if (vb != 0U) {
        memcpy(&s_dir, b, sizeof(s_dir));
        s_active_slot = 1U;
    } else {
        dir_reset_empty();
    }

    recalc_count();
    /* 校正：若 selected_id 已无效，清 0 */
    if (s_dir.selected_id != 0U && MediaStore_FindById(s_dir.selected_id) == 0) {
        s_dir.selected_id = 0U;
    }
}

void MediaStore_Task(void)
{
    if (s_rx_active != 0U) {
        if ((uint32_t)(bsp_millis() - s_rx_last_ms) >= MEDIA_UPLOAD_TIMEOUT_MS) {
            end_upload_session();
        }
    }
}

void MediaStore_GetSpace(uint8_t *out_free_pages, uint8_t *out_max_contig)
{
    uint8_t p;
    uint8_t free_cnt = 0U;
    uint8_t run = 0U;
    uint8_t max_run = 0U;

    for (p = 0U; p < BOARD_MEDIA_PAGE_COUNT; p++) {
        if (bm_get(p) == 0U) {
            free_cnt++;
            run++;
            if (run > max_run) {
                max_run = run;
            }
        } else {
            run = 0U;
        }
    }
    if (out_free_pages != 0) *out_free_pages = free_cnt;
    if (out_max_contig != 0) *out_max_contig = max_run;
}

uint8_t MediaStore_GetValidCount(void)
{
    return s_dir.asset_count;
}

const MediaAssetEntry_t *MediaStore_GetValidAt(uint8_t idx)
{
    uint8_t i;
    uint8_t seen = 0U;

    for (i = 0U; i < MEDIA_MAX_ASSETS; i++) {
        if (s_dir.entries[i].valid != 0U) {
            if (seen == idx) {
                return &s_dir.entries[i];
            }
            seen++;
        }
    }
    return 0;
}

const MediaAssetEntry_t *MediaStore_FindById(uint8_t id)
{
    uint8_t i;

    if (id == 0U) return 0;
    for (i = 0U; i < MEDIA_MAX_ASSETS; i++) {
        if (s_dir.entries[i].valid != 0U && s_dir.entries[i].id == id) {
            return &s_dir.entries[i];
        }
    }
    return 0;
}

const uint8_t *MediaStore_GetAssetPtr(const MediaAssetEntry_t *entry)
{
    if (entry == 0 || entry->valid == 0U || entry->start_page >= BOARD_MEDIA_PAGE_COUNT) {
        return 0;
    }
    return (const uint8_t *)page_addr(entry->start_page);
}

uint8_t MediaStore_GetSelectedId(void)
{
    return s_dir.selected_id;
}

uint8_t MediaStore_GetAutoplay(void)
{
    return ((s_dir.flags & MEDIA_DIR_FLAG_AUTOPLAY) != 0U) ? 1U : 0U;
}

uint8_t MediaStore_IsUploading(void)
{
    return s_rx_active;
}

uint8_t MediaStore_SetConfig(uint8_t selected_id, uint8_t autoplay)
{
    uint16_t new_flags = s_dir.flags;

    if (autoplay != 0U) {
        new_flags |= MEDIA_DIR_FLAG_AUTOPLAY;
    } else {
        new_flags &= (uint16_t)~MEDIA_DIR_FLAG_AUTOPLAY;
    }

    if (s_dir.selected_id == selected_id && s_dir.flags == new_flags) {
        return MEDIA_OK;
    }

    s_dir.selected_id = selected_id;
    s_dir.flags = new_flags;
    return dir_commit();
}

uint8_t MediaStore_DeleteById(uint8_t id)
{
    uint8_t i;

    if (s_rx_active != 0U) {
        return MEDIA_ERR_BAD_STATE;
    }
    if (id == 0U) {
        return MEDIA_ERR_NOT_FOUND;
    }
    for (i = 0U; i < MEDIA_MAX_ASSETS; i++) {
        if (s_dir.entries[i].valid != 0U && s_dir.entries[i].id == id) {
            bm_set_range(s_dir.entries[i].start_page, s_dir.entries[i].page_count, 0U);
            memset(&s_dir.entries[i], 0, sizeof(s_dir.entries[i]));
            if (s_dir.selected_id == id) {
                const MediaAssetEntry_t *first;

                recalc_count();
                first = MediaStore_GetValidAt(0U);
                s_dir.selected_id = (first != 0) ? first->id : 0U;
                if (first == 0) {
                    s_dir.flags &= (uint16_t)~MEDIA_DIR_FLAG_AUTOPLAY;
                }
            }
            return dir_commit();
        }
    }
    return MEDIA_ERR_NOT_FOUND;
}

uint8_t MediaStore_BeginStore(uint8_t id, uint8_t type, uint32_t asset_bytes,
                              uint32_t crc32, uint8_t session,
                              uint8_t *out_start_page, uint8_t *out_page_count,
                              uint8_t *out_free_pages, uint8_t *out_max_contig)
{
    uint8_t need_pages;
    uint8_t start_page = 0U;
    uint8_t free_pages = 0U;
    uint8_t max_contig = 0U;

    if (FwUpdate_IsUploading() != 0U) {
        return MEDIA_ERR_BAD_STATE;
    }

    MediaStore_GetSpace(&free_pages, &max_contig);
    if (out_free_pages != 0) *out_free_pages = free_pages;
    if (out_max_contig != 0) *out_max_contig = max_contig;

    if (id == 0U || (type != MEDIA_ASSET_TYPE_IMAGE && type != MEDIA_ASSET_TYPE_GIF) ||
        asset_bytes < sizeof(MediaAssetHeader_t) ||
        asset_bytes > ((uint32_t)BOARD_MEDIA_PAGE_COUNT * BOARD_MEDIA_PAGE_SIZE)) {
        return MEDIA_ERR_BAD_ASSET;
    }

    /* 若覆盖新 ID 且目录已满，提前拒绝 */
    if (MediaStore_FindById(id) == 0 && s_dir.asset_count >= MEDIA_MAX_ASSETS) {
        return MEDIA_ERR_DIR_FULL;
    }

    need_pages = (uint8_t)((asset_bytes + BOARD_MEDIA_PAGE_SIZE - 1U) / BOARD_MEDIA_PAGE_SIZE);
    if (find_contiguous_free(need_pages, &start_page) == 0U) {
        return MEDIA_ERR_NO_SPACE;
    }

    /* 如果之前有残留会话，直接回收并沿用上传态的流开关记录 */
    if (s_rx_active == 0U) {
        s_rx_prev_stream_en = usbd_comp_get_sensor_stream_enabled();
        usbd_comp_set_sensor_stream_enabled(0U);
    }

    s_rx_active = 1U;
    s_rx_session = session;
    s_rx_id = id;
    s_rx_type = type;
    s_rx_start_page = start_page;
    s_rx_page_count = need_pages;
    s_rx_cur_page_idx = 0U;
    s_rx_stage_pos = 0U;
    s_rx_total_bytes = asset_bytes;
    s_rx_offset = 0U;
    s_rx_expected_crc = crc32;
    s_rx_last_ms = bsp_millis();
    memset(s_stage_buf, 0xFF, sizeof(s_stage_buf));

    if (out_start_page != 0) *out_start_page = start_page;
    if (out_page_count != 0) *out_page_count = need_pages;
    return MEDIA_OK;
}

uint8_t MediaStore_WriteData(uint8_t session, uint32_t offset,
                             const uint8_t *data, uint16_t len,
                             uint32_t *out_next_offset, uint8_t *out_flushed)
{
    uint16_t copied = 0U;
    uint8_t flushed = 0U;

    if (s_rx_active == 0U || s_rx_session != session) {
        return MEDIA_ERR_BAD_STATE;
    }
    s_rx_last_ms = bsp_millis();

    if (offset != s_rx_offset) {
        if (out_next_offset != 0) *out_next_offset = s_rx_offset;
        return MEDIA_ERR_BAD_OFFSET;
    }
    if ((uint32_t)len > (s_rx_total_bytes - s_rx_offset)) {
        return MEDIA_ERR_BAD_LEN;
    }

    while (copied < len) {
        uint16_t space = (uint16_t)(BOARD_MEDIA_PAGE_SIZE - s_rx_stage_pos);
        uint16_t chunk = (uint16_t)(len - copied);

        if (chunk > space) {
            chunk = space;
        }
        memcpy(&s_stage_buf[s_rx_stage_pos], &data[copied], chunk);
        s_rx_stage_pos = (uint16_t)(s_rx_stage_pos + chunk);
        copied = (uint16_t)(copied + chunk);
        s_rx_offset += chunk;

        if (s_rx_stage_pos >= BOARD_MEDIA_PAGE_SIZE) {
            uint8_t rc = flash_flush_stage_page((uint8_t)(s_rx_start_page + s_rx_cur_page_idx));
            if (rc != MEDIA_OK) {
                end_upload_session();
                return rc;
            }
            flushed = 1U;
            s_rx_cur_page_idx++;
            s_rx_stage_pos = 0U;
            memset(s_stage_buf, 0xFF, sizeof(s_stage_buf));
        }
    }

    if (out_next_offset != 0) *out_next_offset = s_rx_offset;
    if (out_flushed != 0) *out_flushed = flushed;
    return MEDIA_OK;
}

uint8_t MediaStore_CommitStore(uint8_t session, uint32_t asset_bytes,
                               uint8_t *out_id, uint8_t *out_page_count,
                               uint16_t *out_frame_count)
{
    MediaAssetHeader_t hdr;
    uint8_t rc;
    uint8_t i;
    int8_t free_idx = -1;
    int8_t old_idx = -1;

    if (s_rx_active == 0U || s_rx_session != session) {
        return MEDIA_ERR_BAD_STATE;
    }
    if (s_rx_offset != s_rx_total_bytes || asset_bytes != s_rx_total_bytes) {
        end_upload_session();
        return MEDIA_ERR_BAD_LEN;
    }

    if (s_rx_stage_pos > 0U) {
        rc = flash_flush_stage_page((uint8_t)(s_rx_start_page + s_rx_cur_page_idx));
        if (rc != MEDIA_OK) {
            end_upload_session();
            return rc;
        }
        s_rx_cur_page_idx++;
        s_rx_stage_pos = 0U;
    }

    rc = validate_asset_in_flash((const uint8_t *)page_addr(s_rx_start_page),
                                 s_rx_total_bytes, s_rx_expected_crc, &hdr);
    if (rc != MEDIA_OK || hdr.type != s_rx_type) {
        end_upload_session();
        return MEDIA_ERR_BAD_ASSET;
    }

    /* 查找旧同 ID 条目与空槽位（先不改 Flash 旧页，提交新目录后再释放位图） */
    for (i = 0U; i < MEDIA_MAX_ASSETS; i++) {
        if (s_dir.entries[i].valid != 0U) {
            if (s_dir.entries[i].id == s_rx_id) {
                old_idx = (int8_t)i;
            }
        } else if (free_idx < 0) {
            free_idx = (int8_t)i;
        }
    }

    if (old_idx >= 0) {
        bm_set_range(s_dir.entries[old_idx].start_page,
                     s_dir.entries[old_idx].page_count, 0U);
        free_idx = old_idx;
    } else if (free_idx < 0) {
        end_upload_session();
        return MEDIA_ERR_DIR_FULL;
    }

    bm_set_range(s_rx_start_page, s_rx_page_count, 1U);
    memset(&s_dir.entries[free_idx], 0, sizeof(MediaAssetEntry_t));
    s_dir.entries[free_idx].valid = 1U;
    s_dir.entries[free_idx].id = s_rx_id;
    s_dir.entries[free_idx].type = hdr.type;
    s_dir.entries[free_idx].start_page = s_rx_start_page;
    s_dir.entries[free_idx].page_count = s_rx_page_count;
    s_dir.entries[free_idx].frame_count = hdr.frame_count;
    s_dir.entries[free_idx].loop_count = hdr.loop_count;
    s_dir.entries[free_idx].asset_bytes = hdr.asset_bytes;
    s_dir.entries[free_idx].crc32 = hdr.crc32;
    memcpy(s_dir.entries[free_idx].label, hdr.label, MEDIA_LABEL_LEN);

    if (s_dir.selected_id == 0U) {
        s_dir.selected_id = s_rx_id;
    }

    rc = dir_commit();
    if (out_id != 0) *out_id = s_rx_id;
    if (out_page_count != 0) *out_page_count = s_rx_page_count;
    if (out_frame_count != 0) *out_frame_count = hdr.frame_count;
    end_upload_session();
    return rc;
}

void MediaStore_AbortStore(void)
{
    end_upload_session();
}
