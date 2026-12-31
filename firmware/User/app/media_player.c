#include "media_player.h"

#include "bsp_clock.h"
#include "display.h"
#include "media_store.h"
#include "ui_config.h"
#include "user_param_flash.h"

#include <string.h>

#define MEDIA_MIN_DELAY_MS     15U
#define MEDIA_DEFAULT_DELAY_MS 100U
#define MEDIA_MAX_ERRORS       3U

static MediaPlayerState_t s_state = MEDIA_PLAYER_IDLE;
static uint8_t s_loaded_id;
static const uint8_t *s_asset_ptr;
static MediaAssetHeader_t s_hdr;
static uint16_t s_frame_idx;
static uint16_t s_loop_done;
static uint32_t s_next_frame_ms;
static uint8_t s_prev_valid;
static uint8_t s_err_count;
static uint8_t s_bad;
static uint8_t s_taking_main;
static uint8_t s_was_main;

static uint8_t s_prev_frame[MEDIA_FRAME_BYTES];
static uint8_t s_cur_frame[MEDIA_FRAME_BYTES];

static uint8_t rle_decode_512(const uint8_t *src, uint16_t src_len, uint8_t *dst)
{
    uint16_t in_pos = 0U;
    uint16_t out_pos = 0U;

    while (in_pos < src_len) {
        uint8_t ctrl = src[in_pos++];
        uint16_t count = (uint16_t)((ctrl & 0x7FU) + 1U);

        if ((uint16_t)(out_pos + count) > MEDIA_FRAME_BYTES) {
            return 1U;
        }
        if ((ctrl & 0x80U) == 0U) {
            /* 原始字节段 1..128 B */
            if ((uint16_t)(in_pos + count) > src_len) {
                return 1U;
            }
            memcpy(&dst[out_pos], &src[in_pos], count);
            in_pos = (uint16_t)(in_pos + count);
        } else {
            /* 重复字节段 1..128 次 */
            uint8_t val;
            if (in_pos >= src_len) {
                return 1U;
            }
            val = src[in_pos++];
            memset(&dst[out_pos], val, count);
        }
        out_pos = (uint16_t)(out_pos + count);
    }

    if (out_pos != MEDIA_FRAME_BYTES) {
        return 1U;
    }
    return 0U;
}

static void fallback_to_main(void)
{
    if (s_taking_main != 0U) {
        s_taking_main = 0U;
        if (UI_MainActive() != 0U) {
            display_main_screen();
        }
    }
}

static uint8_t load_selected_asset(void)
{
    uint8_t id = MediaStore_GetSelectedId();
    const MediaAssetEntry_t *entry = MediaStore_FindById(id);
    const uint8_t *ptr;
    MediaAssetHeader_t hdr;
    uint32_t crc;

    s_asset_ptr = 0;
    s_loaded_id = 0U;
    s_frame_idx = 0U;
    s_loop_done = 0U;
    s_prev_valid = 0U;
    s_err_count = 0U;
    s_bad = 0U;

    if (entry == 0) {
        return 1U;
    }
    ptr = MediaStore_GetAssetPtr(entry);
    if (ptr == 0 || entry->asset_bytes < sizeof(MediaAssetHeader_t)) {
        s_bad = 1U;
        return 1U;
    }

    memcpy(&hdr, ptr, sizeof(hdr));
    if (hdr.magic[0] != MEDIA_ASSET_MAGIC0 ||
        hdr.magic[1] != MEDIA_ASSET_MAGIC1 ||
        hdr.magic[2] != MEDIA_ASSET_MAGIC2 ||
        hdr.magic[3] != MEDIA_ASSET_MAGIC3 ||
        hdr.version != MEDIA_ASSET_VERSION ||
        hdr.width != MEDIA_FRAME_WIDTH ||
        hdr.height != MEDIA_FRAME_HEIGHT ||
        hdr.frame_count == 0U ||
        hdr.asset_bytes != entry->asset_bytes ||
        hdr.crc32 != entry->crc32) {
        s_bad = 1U;
        return 1U;
    }

    crc = UserParam_Crc32Update(0xFFFFFFFFU, ptr, 36U);
    if (hdr.asset_bytes > 40U) {
        crc = UserParam_Crc32Update(crc, ptr + 40U, hdr.asset_bytes - 40U);
    }
    crc = ~crc;
    if (crc != entry->crc32) {
        s_bad = 1U;
        return 1U;
    }

    s_hdr = hdr;
    s_asset_ptr = ptr;
    s_loaded_id = id;
    return 0U;
}

static uint8_t decode_and_show_frame(uint16_t idx, uint16_t *out_delay_ms)
{
    MediaFrameEntry_t fe;
    const uint8_t *src;
    uint16_t i;

    if (s_asset_ptr == 0 || idx >= s_hdr.frame_count) {
        return 1U;
    }

    memcpy(&fe, s_asset_ptr + s_hdr.frame_table_offset + ((uint32_t)idx * sizeof(fe)),
           sizeof(fe));
    if (fe.data_offset < s_hdr.data_offset ||
        fe.data_offset > s_hdr.asset_bytes ||
        (uint32_t)fe.data_len > (s_hdr.asset_bytes - fe.data_offset)) {
        return 1U;
    }

    src = s_asset_ptr + fe.data_offset;
    if ((fe.flags & MEDIA_FRAME_FLAG_RAW) != 0U) {
        if (fe.data_len != MEDIA_FRAME_BYTES) {
            return 1U;
        }
        memcpy(s_cur_frame, src, MEDIA_FRAME_BYTES);
    } else {
        if (rle_decode_512(src, fe.data_len, s_cur_frame) != 0U) {
            return 1U;
        }
    }

    if ((fe.flags & MEDIA_FRAME_FLAG_DELTA) != 0U) {
        if (s_prev_valid == 0U) {
            return 1U;
        }
        for (i = 0U; i < MEDIA_FRAME_BYTES; i++) {
            s_cur_frame[i] ^= s_prev_frame[i];
        }
    }

    if (UserParam_Crc32(s_cur_frame, MEDIA_FRAME_BYTES) != fe.decoded_crc32) {
        return 1U;
    }

    memcpy(s_prev_frame, s_cur_frame, MEDIA_FRAME_BYTES);
    s_prev_valid = 1U;
    s_taking_main = 1U;
    display_blit_frame(s_prev_frame);

    if (out_delay_ms != 0) {
        uint16_t d = (fe.delay_ms == 0U) ? MEDIA_DEFAULT_DELAY_MS : fe.delay_ms;
        if (d < MEDIA_MIN_DELAY_MS) {
            d = MEDIA_MIN_DELAY_MS;
        }
        *out_delay_ms = d;
    }
    return 0U;
}

void MediaPlayer_Init(void)
{
    s_state = MEDIA_PLAYER_IDLE;
    s_loaded_id = 0U;
    s_asset_ptr = 0;
    s_frame_idx = 0U;
    s_loop_done = 0U;
    s_next_frame_ms = 0U;
    s_prev_valid = 0U;
    s_err_count = 0U;
    s_bad = 0U;
    s_taking_main = 0U;
    s_was_main = 0U;

    if (MediaStore_GetSelectedId() != 0U) {
        if (load_selected_asset() != 0U && s_bad != 0U) {
            s_state = MEDIA_PLAYER_ERROR;
        }
    }
}

void MediaPlayer_NotifyConfigChanged(void)
{
    uint8_t sel = MediaStore_GetSelectedId();
    uint8_t auto_on = MediaStore_GetAutoplay();

    s_err_count = 0U;
    s_frame_idx = 0U;
    s_loop_done = 0U;
    s_prev_valid = 0U;
    s_next_frame_ms = bsp_millis();

    if (auto_on == 0U || sel == 0U) {
        s_state = MEDIA_PLAYER_IDLE;
        s_bad = 0U;
        fallback_to_main();
        return;
    }

    if (load_selected_asset() != 0U) {
        s_state = (s_bad != 0U) ? MEDIA_PLAYER_ERROR : MEDIA_PLAYER_IDLE;
        fallback_to_main();
        return;
    }

    s_state = MEDIA_PLAYER_PLAYING;
}

void MediaPlayer_Task(void)
{
    uint8_t is_main = UI_MainActive();
    uint32_t now = bsp_millis();
    uint16_t delay_ms = MEDIA_DEFAULT_DELAY_MS;

    if (is_main == 0U) {
        s_was_main = 0U;
        return;
    }

    if (s_was_main == 0U) {
        /* 刚回到主界面：若开关 ON 且资源有效则立刻重绘当前帧 */
        s_was_main = 1U;
        if (MediaStore_GetAutoplay() != 0U && MediaStore_GetSelectedId() != 0U) {
            if (s_loaded_id != MediaStore_GetSelectedId() || s_asset_ptr == 0) {
                if (load_selected_asset() != 0U) {
                    s_state = (s_bad != 0U) ? MEDIA_PLAYER_ERROR : MEDIA_PLAYER_IDLE;
                    fallback_to_main();
                    return;
                }
            }
            if (s_state == MEDIA_PLAYER_HOLD && s_prev_valid != 0U) {
                s_taking_main = 1U;
                display_blit_frame(s_prev_frame);
            } else if (s_state != MEDIA_PLAYER_ERROR) {
                s_state = MEDIA_PLAYER_PLAYING;
                s_next_frame_ms = now;
            }
        } else {
            s_taking_main = 0U;
        }
    }

    if (MediaStore_GetAutoplay() == 0U || MediaStore_IsUploading() != 0U) {
        return;
    }

    if (s_state != MEDIA_PLAYER_PLAYING) {
        return;
    }

    /* 等待上一次非阻塞 I2C2 DMA 刷新完成 */
    if (display_is_busy() != 0U) {
        return;
    }

    if ((int32_t)(now - s_next_frame_ms) < 0) {
        return;
    }

    if (decode_and_show_frame(s_frame_idx, &delay_ms) != 0U) {
        s_err_count++;
        s_frame_idx = 0U;
        s_prev_valid = 0U;
        s_next_frame_ms = now + MEDIA_DEFAULT_DELAY_MS;
        if (s_err_count >= MEDIA_MAX_ERRORS) {
            s_bad = 1U;
            s_state = MEDIA_PLAYER_ERROR;
            fallback_to_main();
        }
        return;
    }

    s_err_count = 0U;
    s_next_frame_ms = now + delay_ms;

    if (s_hdr.type == MEDIA_ASSET_TYPE_IMAGE || s_hdr.frame_count <= 1U) {
        s_state = MEDIA_PLAYER_HOLD;
        return;
    }

    s_frame_idx++;
    if (s_frame_idx >= s_hdr.frame_count) {
        if (s_hdr.loop_count != 0U) {
            s_loop_done++;
            if (s_loop_done >= s_hdr.loop_count) {
                s_state = MEDIA_PLAYER_HOLD;
                return;
            }
        }
        s_frame_idx = 0U;
        s_prev_valid = 0U;
    }
}

MediaPlayerState_t MediaPlayer_GetState(void)
{
    return s_state;
}

uint8_t MediaPlayer_IsBad(void)
{
    return s_bad;
}

uint8_t MediaPlayer_IsTakingMain(void)
{
    return s_taking_main;
}
