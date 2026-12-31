#include <stdint.h>
#include <string.h>

#include "board.h"
#include "encoder.h"
#include "fw_update.h"
#include "hid_adc_keys.h"
#include "mag_calib.h"
#include "media_player.h"
#include "media_store.h"
#include "usbd_comp_kbd_comm.h"
#include "user_param_flash.h"

#define VND_OUT_SYNC0 0xAAU
#define VND_OUT_SYNC1 0x55U
#define VND_OUT_TAIL  0x00U

/* MD 64 B 扩展帧（传输层协议，与 AA 55 控制帧和 4F 55 传感器帧并行） */
#define MD_TYPE_PING         0x01U
#define MD_TYPE_STREAM_CTRL  0x02U
#define MD_TYPE_ECHO         0x03U
#define MD_TYPE_GET_KEYMAP   0x04U
#define MD_TYPE_START_STORE  0x10U
#define MD_TYPE_DATA         0x11U
#define MD_TYPE_COMMIT       0x12U
#define MD_TYPE_DELETE       0x13U
#define MD_TYPE_QUERY        0x14U
#define MD_TYPE_PLAY         0x15U
#define MD_TYPE_STOP         0x16U
#define MD_TYPE_ABORT        0x17U
#define MD_TYPE_FW_BEGIN     0x20U
#define MD_TYPE_FW_DATA      0x21U
#define MD_TYPE_FW_COMMIT    0x22U
#define MD_TYPE_FW_ABORT     0x23U

#define MD_FLAG_ACK           0x01U
#define MD_FLAG_ERR           0x02U
#define MD_FLAG_STREAM_PAUSED 0x04U

#define MD_ERR_BAD_VERSION   0x01U
#define MD_ERR_BAD_LEN       0x02U
#define MD_ERR_BAD_CRC       0x03U
#define MD_ERR_UNSUPPORTED   0x04U

static uint8_t checksum(const uint8_t *p, uint8_t n)
{
    uint16_t sum = 0U;
    uint8_t i;
    for (i = 0U; i < n; ++i) sum = (uint16_t)(sum + p[i]);
    return (uint8_t)sum;
}

static uint16_t rd_u16(const uint8_t *p)
{
    return (uint16_t)p[0] | ((uint16_t)p[1] << 8);
}

static uint32_t rd_u32(const uint8_t *p)
{
    return (uint32_t)p[0] |
           ((uint32_t)p[1] << 8) |
           ((uint32_t)p[2] << 16) |
           ((uint32_t)p[3] << 24);
}

static void wr_u16(uint8_t *p, uint16_t v)
{
    p[0] = (uint8_t)v;
    p[1] = (uint8_t)(v >> 8);
}

static void wr_u32(uint8_t *p, uint32_t v)
{
    p[0] = (uint8_t)v;
    p[1] = (uint8_t)(v >> 8);
    p[2] = (uint8_t)(v >> 16);
    p[3] = (uint8_t)(v >> 24);
}

/* CRC-16/CCITT-FALSE: poly=0x1021, init=0xFFFF, non-reflected, xorout=0x0000 */
static uint16_t crc16_update(uint16_t crc, const uint8_t *data, uint16_t len)
{
    uint16_t i;
    uint8_t b;

    for (i = 0U; i < len; ++i) {
        crc ^= (uint16_t)((uint16_t)data[i] << 8);
        for (b = 0U; b < 8U; ++b) {
            if ((crc & 0x8000U) != 0U) {
                crc = (uint16_t)((crc << 1) ^ 0x1021U);
            } else {
                crc = (uint16_t)(crc << 1);
            }
        }
    }
    return crc;
}

static uint16_t md_frame_crc16(const uint8_t *frame, uint16_t payload_len)
{
    uint16_t crc = 0xFFFFU;

    crc = crc16_update(crc, frame, 14U);
    if (payload_len != 0U) {
        crc = crc16_update(crc, &frame[USBD_COMP_VND_MD_HDR_LEN], payload_len);
    }
    return crc;
}

static void md_send_response(uint8_t msg_type, uint8_t session, uint8_t is_err,
                             uint16_t seq, uint32_t offset,
                             const uint8_t *payload, uint16_t payload_len)
{
    uint8_t resp[USBD_COMP_VND_IN_LEN];
    uint8_t flags = MD_FLAG_ACK;

    if (payload_len > USBD_COMP_VND_MD_MAX_PAYLOAD) {
        payload_len = USBD_COMP_VND_MD_MAX_PAYLOAD;
    }
    if (is_err != 0U) {
        flags |= MD_FLAG_ERR;
    }
    if (usbd_comp_get_sensor_stream_enabled() == 0U) {
        flags |= MD_FLAG_STREAM_PAUSED;
    }

    memset(resp, 0, sizeof(resp));
    resp[0] = USBD_COMP_VND_MD_MAGIC0;
    resp[1] = USBD_COMP_VND_MD_MAGIC1;
    resp[2] = USBD_COMP_VND_MD_VERSION;
    resp[3] = msg_type;
    resp[4] = session;
    resp[5] = flags;
    wr_u16(&resp[6], seq);
    wr_u32(&resp[8], offset);
    wr_u16(&resp[12], payload_len);
    if ((payload != 0) && (payload_len != 0U)) {
        memcpy(&resp[USBD_COMP_VND_MD_HDR_LEN], payload, payload_len);
    }
    wr_u16(&resp[14], md_frame_crc16(resp, payload_len));
    (void)usbd_comp_send_vnd_priority(resp);
}

static void md_send_err(uint8_t msg_type, uint8_t session, uint16_t seq,
                        uint32_t offset, uint8_t err_code)
{
    md_send_response(msg_type, session, 1U, seq, offset, &err_code, 1U);
}

static uint8_t parse_md_out(const uint8_t *p, uint16_t len)
{
    uint8_t version;
    uint8_t msg_type;
    uint8_t session;
    uint16_t seq;
    uint32_t offset;
    uint16_t payload_len;
    uint16_t rx_crc;
    uint16_t calc_crc;

    if (len < USBD_COMP_VND_MD_HDR_LEN) {
        return 0U;
    }

    version = p[2];
    msg_type = p[3];
    session = p[4];
    seq = rd_u16(&p[6]);
    offset = rd_u32(&p[8]);
    payload_len = rd_u16(&p[12]);
    rx_crc = rd_u16(&p[14]);

    if (version != USBD_COMP_VND_MD_VERSION) {
        md_send_err(msg_type, session, seq, offset, MD_ERR_BAD_VERSION);
        return 0U;
    }
    if ((payload_len > USBD_COMP_VND_MD_MAX_PAYLOAD) ||
        (len < (uint16_t)(USBD_COMP_VND_MD_HDR_LEN + payload_len))) {
        md_send_err(msg_type, session, seq, offset, MD_ERR_BAD_LEN);
        return 0U;
    }

    calc_crc = md_frame_crc16(p, payload_len);
    if (rx_crc != calc_crc) {
        md_send_err(msg_type, session, seq, offset, MD_ERR_BAD_CRC);
        return 0U;
    }

    switch (msg_type) {
    case MD_TYPE_PING: {
        uint8_t info[8];
        uint16_t rate_hz = usbd_comp_get_heartbeat_rate_hz();

        info[0] = USBD_COMP_VND_MD_VERSION;
        info[1] = USBD_COMP_VND_OUT_LEN;
        info[2] = USBD_COMP_VND_IN_LEN;
        info[3] = USBD_COMP_VND_MD_MAX_PAYLOAD;
        info[4] = usbd_comp_get_sensor_stream_enabled();
        info[5] = USBD_COMP_VND_OUT_QUEUE_USABLE;
        wr_u16(&info[6], rate_hz);
        md_send_response(msg_type, session, 0U, seq, offset, info, sizeof(info));
        return 1U;
    }

    case MD_TYPE_STREAM_CTRL: {
        uint8_t enabled = (offset == 0U) ? 1U : 0U;
        uint8_t st;

        usbd_comp_set_sensor_stream_enabled(enabled);
        st = usbd_comp_get_sensor_stream_enabled();
        md_send_response(msg_type, session, 0U, seq, (uint32_t)st, &st, 1U);
        return 1U;
    }

    case MD_TYPE_ECHO:
        md_send_response(msg_type, session, 0U, seq, offset,
                         &p[USBD_COMP_VND_MD_HDR_LEN], payload_len);
        return 1U;

    case MD_TYPE_GET_KEYMAP: {
        uint8_t km[8];
        uint8_t i;

        for (i = 0U; i < 4U; ++i) {
            km[i] = HID_AdcKeys_GetSlotUsage(i);
        }
        km[4] = Encoder_GetKeyUsage();
        km[5] = Encoder_GetCwAction();
        km[6] = Encoder_GetCcwAction();
        km[7] = 0U;
        md_send_response(msg_type, session, 0U, seq, offset, km, sizeof(km));
        return 1U;
    }

    case MD_TYPE_START_STORE: {
        const uint8_t *pl = &p[USBD_COMP_VND_MD_HDR_LEN];
        uint8_t id, type;
        uint32_t asset_bytes, crc32;
        uint8_t start_page = 0U, page_count = 0U;
        uint8_t free_pages = 0U, max_contig = 0U;
        uint8_t rc;

        if (payload_len < 12U) {
            md_send_err(msg_type, session, seq, offset, MD_ERR_BAD_LEN);
            return 0U;
        }
        id = pl[0];
        type = pl[1];
        asset_bytes = rd_u32(&pl[4]);
        crc32 = rd_u32(&pl[8]);
        rc = MediaStore_BeginStore(id, type, asset_bytes, crc32, session,
                                   &start_page, &page_count, &free_pages, &max_contig);
        if (rc != MEDIA_OK) {
            uint8_t err_pl[3];
            err_pl[0] = rc;
            err_pl[1] = free_pages;
            err_pl[2] = max_contig;
            md_send_response(msg_type, session, 1U, seq, offset, err_pl, sizeof(err_pl));
            return 0U;
        }
        {
            uint8_t ok_pl[4];
            ok_pl[0] = session;
            ok_pl[1] = start_page;
            ok_pl[2] = page_count;
            ok_pl[3] = 0U;
            md_send_response(msg_type, session, 0U, seq, offset, ok_pl, sizeof(ok_pl));
        }
        return 1U;
    }

    case MD_TYPE_DATA: {
        uint32_t next_offset = 0U;
        uint8_t flushed = 0U;
        uint8_t rc;

        rc = MediaStore_WriteData(session, offset, &p[USBD_COMP_VND_MD_HDR_LEN],
                                  payload_len, &next_offset, &flushed);
        if (rc != MEDIA_OK) {
            uint8_t err_pl[5];
            err_pl[0] = rc;
            wr_u32(&err_pl[1], next_offset);
            md_send_response(msg_type, session, 1U, seq, offset, err_pl, sizeof(err_pl));
            return 0U;
        }
        {
            uint8_t ok_pl[8];
            wr_u32(&ok_pl[0], next_offset);
            wr_u16(&ok_pl[4], flushed);
            wr_u16(&ok_pl[6], 0U);
            md_send_response(msg_type, session, 0U, seq, next_offset, ok_pl, sizeof(ok_pl));
        }
        return 1U;
    }

    case MD_TYPE_COMMIT: {
        uint8_t id = 0U, page_count = 0U;
        uint16_t frame_count = 0U;
        uint8_t rc = MediaStore_CommitStore(session, offset, &id, &page_count, &frame_count);

        if (rc != MEDIA_OK) {
            md_send_err(msg_type, session, seq, offset, rc);
            return 0U;
        }
        MediaPlayer_NotifyConfigChanged();
        {
            uint8_t ok_pl[4];
            ok_pl[0] = id;
            ok_pl[1] = page_count;
            wr_u16(&ok_pl[2], frame_count);
            md_send_response(msg_type, session, 0U, seq, offset, ok_pl, sizeof(ok_pl));
        }
        return 1U;
    }

    case MD_TYPE_DELETE: {
        uint8_t id = (uint8_t)(offset & 0xFFU);
        uint8_t rc = MediaStore_DeleteById(id);
        uint8_t free_pages = 0U, max_contig = 0U;

        if (rc != MEDIA_OK) {
            md_send_err(msg_type, session, seq, offset, rc);
            return 0U;
        }
        MediaPlayer_NotifyConfigChanged();
        MediaStore_GetSpace(&free_pages, &max_contig);
        {
            uint8_t ok_pl[3];
            ok_pl[0] = id;
            ok_pl[1] = free_pages;
            ok_pl[2] = max_contig;
            md_send_response(msg_type, session, 0U, seq, offset, ok_pl, sizeof(ok_pl));
        }
        return 1U;
    }

    case MD_TYPE_QUERY: {
        if (offset == 0xFFU) {
            uint8_t free_pages = 0U, max_contig = 0U;
            uint8_t sum_pl[8];

            MediaStore_GetSpace(&free_pages, &max_contig);
            sum_pl[0] = MediaStore_GetSelectedId();
            sum_pl[1] = MediaStore_GetAutoplay();
            sum_pl[2] = MediaStore_GetValidCount();
            sum_pl[3] = free_pages;
            sum_pl[4] = max_contig;
            sum_pl[5] = BOARD_MEDIA_PAGE_COUNT;
            sum_pl[6] = MEDIA_MAX_ASSETS;
            sum_pl[7] = (uint8_t)MediaPlayer_GetState();
            md_send_response(msg_type, session, 0U, seq, offset, sum_pl, sizeof(sum_pl));
            return 1U;
        } else {
            const MediaAssetEntry_t *e = MediaStore_GetValidAt((uint8_t)offset);
            uint8_t ent_pl[24];

            if (e == 0) {
                md_send_err(msg_type, session, seq, offset, MEDIA_ERR_NOT_FOUND);
                return 0U;
            }
            ent_pl[0] = e->id;
            ent_pl[1] = e->type;
            ent_pl[2] = e->start_page;
            ent_pl[3] = e->page_count;
            wr_u16(&ent_pl[4], e->frame_count);
            wr_u16(&ent_pl[6], e->loop_count);
            wr_u32(&ent_pl[8], e->asset_bytes);
            wr_u32(&ent_pl[12], e->crc32);
            memcpy(&ent_pl[16], e->label, MEDIA_LABEL_LEN);
            md_send_response(msg_type, session, 0U, seq, offset, ent_pl, sizeof(ent_pl));
            return 1U;
        }
    }

    case MD_TYPE_PLAY: {
        uint8_t id = (uint8_t)(offset & 0xFFU);
        uint8_t target = (id != 0U) ? id : MediaStore_GetSelectedId();
        uint8_t rc;
        uint8_t ok_pl[3];

        if (target == 0U || MediaStore_FindById(target) == 0) {
            md_send_err(msg_type, session, seq, offset, MEDIA_ERR_NOT_FOUND);
            return 0U;
        }
        rc = MediaStore_SetConfig(target, 1U);
        if (rc != MEDIA_OK) {
            md_send_err(msg_type, session, seq, offset, rc);
            return 0U;
        }
        MediaPlayer_NotifyConfigChanged();
        ok_pl[0] = MediaStore_GetSelectedId();
        ok_pl[1] = MediaStore_GetAutoplay();
        ok_pl[2] = (uint8_t)MediaPlayer_GetState();
        md_send_response(msg_type, session, 0U, seq, offset, ok_pl, sizeof(ok_pl));
        return 1U;
    }

    case MD_TYPE_STOP: {
        uint8_t rc = MediaStore_SetConfig(MediaStore_GetSelectedId(), 0U);
        uint8_t ok_pl[3];

        if (rc != MEDIA_OK) {
            md_send_err(msg_type, session, seq, offset, rc);
            return 0U;
        }
        MediaPlayer_NotifyConfigChanged();
        ok_pl[0] = MediaStore_GetSelectedId();
        ok_pl[1] = MediaStore_GetAutoplay();
        ok_pl[2] = (uint8_t)MediaPlayer_GetState();
        md_send_response(msg_type, session, 0U, seq, offset, ok_pl, sizeof(ok_pl));
        return 1U;
    }

    case MD_TYPE_ABORT: {
        uint8_t z = 0U;
        MediaStore_AbortStore();
        md_send_response(msg_type, session, 0U, seq, offset, &z, 1U);
        return 1U;
    }

    case MD_TYPE_FW_BEGIN: {
        uint32_t fw_size;
        uint32_t fw_crc32;
        uint32_t target_base;
        uint8_t start_page = 0U;
        uint8_t page_count = 0U;
        uint8_t rc;
        uint8_t ok_pl[6];

        if (payload_len < 12U) {
            md_send_err(msg_type, session, seq, offset, MD_ERR_BAD_LEN);
            return 0U;
        }
        fw_size = rd_u32(&p[USBD_COMP_VND_MD_HDR_LEN + 0U]);
        fw_crc32 = rd_u32(&p[USBD_COMP_VND_MD_HDR_LEN + 4U]);
        target_base = rd_u32(&p[USBD_COMP_VND_MD_HDR_LEN + 8U]);
        rc = FwUpdate_Begin(fw_size, fw_crc32, target_base, session, &start_page, &page_count);
        if (rc != MEDIA_OK) {
            md_send_err(msg_type, session, seq, offset, rc);
            return 0U;
        }
        ok_pl[0] = start_page;
        ok_pl[1] = page_count;
        wr_u16(&ok_pl[2], (uint16_t)(FW_UPDATE_MAX_BYTES / 1024U));
        wr_u16(&ok_pl[4], 1U);
        md_send_response(msg_type, session, 0U, seq, offset, ok_pl, sizeof(ok_pl));
        return 1U;
    }

    case MD_TYPE_FW_DATA: {
        uint32_t next_off = 0U;
        uint8_t flushed = 0U;
        uint8_t rc;
        uint8_t ok_pl[5];

        if (payload_len == 0U) {
            md_send_err(msg_type, session, seq, offset, MD_ERR_BAD_LEN);
            return 0U;
        }
        rc = FwUpdate_WriteData(session, offset, &p[USBD_COMP_VND_MD_HDR_LEN],
                                payload_len, &next_off, &flushed);
        if (rc != MEDIA_OK) {
            md_send_err(msg_type, session, seq, offset, rc);
            return 0U;
        }
        wr_u32(&ok_pl[0], next_off);
        ok_pl[4] = flushed;
        md_send_response(msg_type, session, 0U, seq, offset, ok_pl, sizeof(ok_pl));
        return 1U;
    }

    case MD_TYPE_FW_COMMIT: {
        uint32_t fw_size;
        uint32_t fw_crc32;
        uint8_t page_count = 0U;
        uint8_t rc;
        uint8_t ok_pl[9];

        if (payload_len < 8U) {
            md_send_err(msg_type, session, seq, offset, MD_ERR_BAD_LEN);
            return 0U;
        }
        fw_size = rd_u32(&p[USBD_COMP_VND_MD_HDR_LEN + 0U]);
        fw_crc32 = rd_u32(&p[USBD_COMP_VND_MD_HDR_LEN + 4U]);
        rc = FwUpdate_Commit(session, fw_size, fw_crc32, &page_count);
        if (rc != MEDIA_OK) {
            md_send_err(msg_type, session, seq, offset, rc);
            return 0U;
        }
        wr_u32(&ok_pl[0], fw_size);
        wr_u32(&ok_pl[4], fw_crc32);
        ok_pl[8] = page_count;
        md_send_response(msg_type, session, 0U, seq, offset, ok_pl, sizeof(ok_pl));
        return 1U;
    }

    case MD_TYPE_FW_ABORT: {
        uint8_t z = 0U;
        FwUpdate_Abort();
        md_send_response(msg_type, session, 0U, seq, offset, &z, 1U);
        return 1U;
    }

    default:
        md_send_err(msg_type, session, seq, offset, MD_ERR_UNSUPPORTED);
        return 0U;
    }
}

/* 上位机校准 slot 与总览显示使用同一套帧下标（通道 1..4 → 3,0,1,2），
   逆映射回固件 ADC 槽位：协议 slot 0..3 → ADC 1,2,3,0 */
static const uint8_t s_cal_slot_to_adc[4] = {1U, 2U, 3U, 0U};

static uint8_t parse_vendor_out(const uint8_t *buf, uint16_t len)
{
    uint16_t base = 0U;
    const uint8_t *p;
    uint8_t cmd;
    if (buf == 0) return 0U;

    /* 优先识别 64 B MD 扩展帧（兼容前置 Report ID 0x00） */
    if ((len >= 2U) &&
        (buf[0] == USBD_COMP_VND_MD_MAGIC0) &&
        (buf[1] == USBD_COMP_VND_MD_MAGIC1)) {
        return parse_md_out(buf, len);
    }
    if ((len >= 3U) && (buf[0] == 0U) &&
        (buf[1] == USBD_COMP_VND_MD_MAGIC0) &&
        (buf[2] == USBD_COMP_VND_MD_MAGIC1)) {
        return parse_md_out(&buf[1], (uint16_t)(len - 1U));
    }

    if (len >= 2U && buf[0] == 0U && buf[1] == VND_OUT_SYNC0) base = 1U;
    if (len < (uint16_t)(base + 5U)) return 0U;
    p = &buf[base];
    if (p[0] != VND_OUT_SYNC0 || p[1] != VND_OUT_SYNC1) return 0U;
    cmd = p[2];

    if ((cmd <= 0x07U) || (cmd >= 0x11U && cmd <= 0x18U) ||
        (cmd >= 0x30U && cmd <= 0x35U)) {
        uint16_t value;
        if (len < (uint16_t)(base + 7U) || p[6] != VND_OUT_TAIL ||
            checksum(&p[2], 3U) != p[5]) return 0U;
        value = rd_u16(&p[3]);
        if (cmd <= 0x07U) {
            /* 通道直连：上位机通道 1..4 ↔ 固件 ADC0..3（槽位 0..3），偶=按下 / 奇=释放 */
            HID_AdcKeys_SetSlotThreshold((uint8_t)(cmd >> 1U),
                                         (uint8_t)((cmd & 1U) == 0U), value);
        } else if (cmd >= 0x30U && cmd <= 0x33U) {
            HID_AdcKeys_SetSlotUsage((uint8_t)(cmd - 0x30U), (uint8_t)value);
        } else if (cmd == 0x34U) {
            Encoder_SetKeyUsage((uint8_t)(value & 0xFFU));
        } else if (cmd == 0x35U) {
            Encoder_SetCwAction((uint8_t)(value & 0xFFU));
            Encoder_SetCcwAction((uint8_t)(value >> 8U));
        } else if (cmd <= 0x14U) {
            HID_AdcKeys_SetRtSensitivity((uint8_t)(cmd - 0x11U), value);
        } else {
            HID_AdcKeys_SetRtPressDelta((uint8_t)(cmd - 0x15U), value);
        }
        return 1U;
    }

    if (cmd == 0x10U) {
        if (len < (uint16_t)(base + 6U) || p[5] != VND_OUT_TAIL ||
            checksum(&p[2], 2U) != p[4]) return 0U;
        if (p[3] == 0x01U) HID_AdcKeys_SetRtEnabled(1U);
        else if (p[3] == 0x02U) HID_AdcKeys_SetRtEnabled(0U);
        return 1U;
    }

    /* 固化：AA 55 20 chk 00 —— 由主循环上下文擦写参数页 */
    if (cmd == 0x20U) {
        if (len < (uint16_t)(base + 5U) || p[4] != VND_OUT_TAIL ||
            checksum(&p[2], 1U) != p[3]) return 0U;
        (void)UserParam_SaveNow();
        return 1U;
    }

    /* 回读请求：AA 55 21 chk 00 —— 参数随 Vendor IN 帧上报，无副作用 */
    if (cmd == 0x21U) {
        if (len < (uint16_t)(base + 5U) || p[4] != VND_OUT_TAIL ||
            checksum(&p[2], 1U) != p[3]) return 0U;
        return 1U;
    }

    /* 磁轴校准：AA 55 40 slot phase chk 00（slot 为上位机帧下标） */
    if (cmd == 0x40U) {
        uint8_t slot;
        if (len < (uint16_t)(base + 7U) || p[6] != VND_OUT_TAIL ||
            checksum(&p[2], 3U) != p[5] || p[3] >= 4U || p[4] > 5U) return 0U;
        slot = s_cal_slot_to_adc[p[3]];
        switch (p[4]) {
            case 0x00U: (void)MagCalib_Start(slot); break;
            case 0x01U: (void)MagCalib_RequestCaptureRest(slot); break;
            case 0x02U: (void)MagCalib_RequestCaptureBottom(slot); break;
            case 0x03U: MagCalib_Clear(slot); UserParam_MarkDirty(); break;
            case 0x04U: (void)MagCalib_AutoStart(slot); break;
            case 0x05U: MagCalib_AutoAbort(); break;
            default: break;
        }
        return 1U;
    }

    /* 清除全部校准：AA 55 41 chk 00 */
    if (cmd == 0x41U) {
        if (len < (uint16_t)(base + 5U) || p[4] != VND_OUT_TAIL ||
            checksum(&p[2], 1U) != p[3]) return 0U;
        MagCalib_ClearAll();
        UserParam_MarkDirty();
        return 1U;
    }

    /* 回报率设置：AA 55 50 code chk 00（0=1000Hz，1=8000Hz） */
    if (cmd == 0x50U) {
        if (len < (uint16_t)(base + 6U) || p[5] != VND_OUT_TAIL ||
            checksum(&p[2], 2U) != p[4]) return 0U;
        if (p[3] == 0x00U) {
            usbd_comp_set_heartbeat_rate_hz(USBD_COMP_HEARTBEAT_RATE_1K_HZ);
            UserParam_MarkDirty();
        } else if (p[3] == 0x01U) {
            usbd_comp_set_heartbeat_rate_hz(USBD_COMP_HEARTBEAT_RATE_8K_HZ);
            UserParam_MarkDirty();
        } else {
            return 0U;
        }
        return 1U;
    }
    return 0U;
}

void app_vendor_out_task(void)
{
    uint8_t report[USBD_COMP_VND_OUT_LEN];
    uint16_t len;

    while (usbd_comp_take_vnd_out(report, sizeof(report), &len) == 0U) {
        (void)parse_vendor_out(report, len);
    }
}
