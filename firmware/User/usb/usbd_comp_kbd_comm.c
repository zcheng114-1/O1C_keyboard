#include "usbd_comp_kbd_comm.h"
#include "bsp_clock.h"
#include "ch32v30x.h"
#include "encoder.h"
#include "hid_adc_keys.h"
#include "hid_keyboard_api.h"
#include "mag_calib.h"
#include "usbd_port.h"
#include <string.h>

#define QUEUE_DEPTH 8U
#define VND_OUT_QUEUE_DEPTH (USBD_COMP_VND_OUT_QUEUE_USABLE + 1U)
#define VND_PRIO_QUEUE_DEPTH 2U

#define VND_BUSY_NONE   0U
#define VND_BUSY_SENSOR 1U
#define VND_BUSY_PRIO   2U

/* 上位机通道 1..4 读取的帧数组下标依次为 3、0、1、2；
   ADC 槽位 s 的数据写入 s_slot_frame_index[s]，实现 ADC0..3 ↔ 通道 1..4 */
static const uint8_t s_slot_frame_index[4] = {3U, 0U, 1U, 2U};

static uint8_t s_kbd_pending[USBD_COMP_KBD_REPORT_LEN];
static uint8_t s_vnd_q[QUEUE_DEPTH][USBD_COMP_VND_IN_LEN];
static uint8_t s_vnd_prio_q[VND_PRIO_QUEUE_DEPTH][USBD_COMP_VND_IN_LEN];
static uint8_t s_vnd_out_q[VND_OUT_QUEUE_DEPTH][USBD_COMP_VND_OUT_LEN];
static uint16_t s_vnd_out_len_q[VND_OUT_QUEUE_DEPTH];
static volatile uint8_t s_kbd_pending_valid;
static volatile uint8_t s_vnd_head, s_vnd_tail, s_vnd_count;
static volatile uint8_t s_vnd_prio_head, s_vnd_prio_tail, s_vnd_prio_count;
static volatile uint8_t s_vnd_out_head, s_vnd_out_tail;
static volatile uint8_t s_kbd_busy, s_vnd_busy, s_vnd_busy_src, s_cons_busy;
static volatile uint8_t s_cons_pending, s_cons_pending_valid;
static uint8_t s_cons_last_tx, s_cons_last_tx_valid;
static volatile uint16_t s_cons_busy_sofs;
static volatile uint8_t s_sensor_stream_enabled = 1U;
static uint32_t s_vnd_seq;
static volatile uint16_t s_heartbeat_rate_hz = USBD_COMP_HEARTBEAT_RATE_1K_HZ;
static volatile uint8_t s_heartbeat_div = 8U;
static volatile uint8_t s_heartbeat_count;
static uint8_t s_kbd_last_tx[USBD_COMP_KBD_REPORT_LEN];
static uint8_t s_kbd_last_tx_valid;
static volatile uint16_t s_kbd_busy_sofs;
static volatile uint16_t s_vnd_busy_sofs;

volatile uint32_t g_dbg_kbd_tx;
volatile uint32_t g_dbg_kbd_ack;
volatile uint32_t g_dbg_kbd_recover;
volatile uint32_t g_dbg_vnd_recover;
volatile uint8_t g_dbg_kbd_last[USBD_COMP_KBD_REPORT_LEN];

static void wr_u16_le(uint8_t *p, uint16_t v)
{
    p[0] = (uint8_t)v;
    p[1] = (uint8_t)(v >> 8);
}

void usbd_comp_init(void)
{
    s_kbd_pending_valid = 0U;
    s_vnd_head = s_vnd_tail = s_vnd_count = 0U;
    s_vnd_prio_head = s_vnd_prio_tail = s_vnd_prio_count = 0U;
    s_vnd_out_head = s_vnd_out_tail = 0U;
    s_kbd_busy = 0U;
    s_vnd_busy = 0U;
    s_vnd_busy_src = VND_BUSY_NONE;
    s_cons_busy = 0U;
    s_cons_pending = 0U;
    s_cons_pending_valid = 0U;
    s_cons_last_tx = 0U;
    s_cons_last_tx_valid = 0U;
    s_kbd_busy_sofs = 0U;
    s_vnd_busy_sofs = 0U;
    s_cons_busy_sofs = 0U;
    s_sensor_stream_enabled = 1U;
    s_vnd_seq = 0U;
    s_heartbeat_rate_hz = USBD_COMP_HEARTBEAT_RATE_1K_HZ;
    s_heartbeat_div = 8U;
    s_heartbeat_count = 0U;
    s_kbd_last_tx_valid = 0U;
}

void usbd_comp_configured(void)
{
    s_kbd_pending_valid = 0U;
    s_vnd_head = s_vnd_tail = s_vnd_count = 0U;
    s_vnd_prio_head = s_vnd_prio_tail = s_vnd_prio_count = 0U;
    s_vnd_out_head = s_vnd_out_tail = 0U;
    s_kbd_busy = 0U;
    s_vnd_busy = 0U;
    s_vnd_busy_src = VND_BUSY_NONE;
    s_cons_busy = 0U;
    s_cons_pending = 0U;
    s_cons_pending_valid = 0U;
    s_cons_last_tx = 0U;
    s_cons_last_tx_valid = 0U;
    s_kbd_busy_sofs = 0U;
    s_vnd_busy_sofs = 0U;
    s_cons_busy_sofs = 0U;
    s_sensor_stream_enabled = 1U;
    s_heartbeat_count = 0U;
    s_kbd_last_tx_valid = 0U;
    HID_Kbd_ResetSync();
    HID_Consumer_ResetSync();
}

static uint32_t irq_save(void)
{
    uint32_t gintenr;
    __asm volatile ("csrr %0, 0x800" : "=r" (gintenr));
    __disable_irq();
    return gintenr;
}

static void irq_restore(uint32_t gintenr)
{
    __asm volatile ("csrs 0x800, %0" : : "r" (gintenr & 0x88U));
}

void usbd_comp_set_sensor_stream_enabled(uint8_t enabled)
{
    uint32_t irq = irq_save();
    s_sensor_stream_enabled = (enabled != 0U) ? 1U : 0U;
    s_heartbeat_count = 0U;
    if (s_sensor_stream_enabled == 0U) {
        /* 清空尚未发出的传感器帧（若当前正在途，仍等其 ACK 后再出队） */
        if (s_vnd_busy_src == VND_BUSY_SENSOR) {
            if (s_vnd_count > 1U) {
                s_vnd_head = (uint8_t)((s_vnd_tail + 1U) % QUEUE_DEPTH);
                s_vnd_count = 1U;
            }
        } else {
            s_vnd_head = s_vnd_tail = s_vnd_count = 0U;
        }
    }
    irq_restore(irq);
}

uint8_t usbd_comp_get_sensor_stream_enabled(void)
{
    return s_sensor_stream_enabled;
}

void usbd_comp_set_heartbeat_rate_hz(uint16_t rate_hz)
{
    if (rate_hz == USBD_COMP_HEARTBEAT_RATE_8K_HZ) {
        s_heartbeat_rate_hz = USBD_COMP_HEARTBEAT_RATE_8K_HZ;
        s_heartbeat_div = 1U;
    } else {
        s_heartbeat_rate_hz = USBD_COMP_HEARTBEAT_RATE_1K_HZ;
        s_heartbeat_div = 8U;
    }
    s_heartbeat_count = 0U;
}

uint16_t usbd_comp_get_heartbeat_rate_hz(void)
{
    return s_heartbeat_rate_hz;
}

static void start_kbd(void)
{
    if (s_kbd_busy != 0U) {
        return;
    }
    if (s_kbd_pending_valid != 0U) {
        uint8_t rep[USBD_COMP_KBD_REPORT_LEN];

        memcpy(rep, s_kbd_pending, USBD_COMP_KBD_REPORT_LEN);
        s_kbd_pending_valid = 0U;
        if ((s_kbd_last_tx_valid != 0U) &&
            (memcmp(rep, s_kbd_last_tx, USBD_COMP_KBD_REPORT_LEN) == 0)) {
            usbd_port_in_nak(0x81U);
            return;
        }
        (void)memcpy(s_kbd_last_tx, rep, USBD_COMP_KBD_REPORT_LEN);
        s_kbd_last_tx_valid = 1U;
        g_dbg_kbd_tx++;
        {
            uint8_t dbg_i;
            for (dbg_i = 0U; dbg_i < USBD_COMP_KBD_REPORT_LEN; dbg_i++) {
                g_dbg_kbd_last[dbg_i] = rep[dbg_i];
            }
        }
        s_kbd_busy = 1U;
        s_kbd_busy_sofs = 0U;
        (void)usbd_port_transmit(0x81U, rep, USBD_COMP_KBD_REPORT_LEN);
        return;
    }
    usbd_port_in_nak(0x81U);
}

static void start_vnd(void)
{
    if (s_vnd_busy != 0U) {
        return;
    }
    if (s_vnd_prio_count != 0U) {
        s_vnd_busy = 1U;
        s_vnd_busy_src = VND_BUSY_PRIO;
        s_vnd_busy_sofs = 0U;
        (void)usbd_port_transmit(0x82U, s_vnd_prio_q[s_vnd_prio_tail], USBD_COMP_VND_IN_LEN);
    } else if (s_vnd_count != 0U) {
        s_vnd_busy = 1U;
        s_vnd_busy_src = VND_BUSY_SENSOR;
        s_vnd_busy_sofs = 0U;
        (void)usbd_port_transmit(0x82U, s_vnd_q[s_vnd_tail], USBD_COMP_VND_IN_LEN);
    } else {
        s_vnd_busy_src = VND_BUSY_NONE;
        s_vnd_busy_sofs = 0U;
        usbd_port_in_nak(0x82U);
    }
}

static void start_cons(void)
{
    if (s_cons_busy != 0U) {
        return;
    }
    if (s_cons_pending_valid != 0U) {
        uint8_t bits = s_cons_pending;

        s_cons_pending_valid = 0U;
        if ((s_cons_last_tx_valid != 0U) && (bits == s_cons_last_tx)) {
            usbd_port_in_nak(0x83U);
            return;
        }
        s_cons_last_tx = bits;
        s_cons_last_tx_valid = 1U;
        s_cons_busy = 1U;
        s_cons_busy_sofs = 0U;
        (void)usbd_port_transmit(0x83U, &bits, 1U);
        return;
    }
    usbd_port_in_nak(0x83U);
}

uint8_t usbd_comp_send_kbd_report(const uint8_t report[USBD_COMP_KBD_REPORT_LEN])
{
    uint32_t irq = irq_save();
    /* 键盘只保留最新待发状态：在途期间覆盖旧待发帧，绝不积压历史按/放队列 */
    memcpy(s_kbd_pending, report, USBD_COMP_KBD_REPORT_LEN);
    s_kbd_pending_valid = 1U;
    start_kbd();
    irq_restore(irq);
    return 0U;
}

uint8_t usbd_comp_send_consumer_report(uint8_t bits)
{
    uint32_t irq = irq_save();
    s_cons_pending = bits;
    s_cons_pending_valid = 1U;
    start_cons();
    irq_restore(irq);
    return 0U;
}

uint8_t usbd_comp_send_vnd_report(const uint8_t report[USBD_COMP_VND_IN_LEN])
{
    uint32_t irq = irq_save();
    if (s_vnd_count >= QUEUE_DEPTH) {
        irq_restore(irq);
        return 2U;
    }
    memcpy(s_vnd_q[s_vnd_head], report, USBD_COMP_VND_IN_LEN);
    s_vnd_head = (uint8_t)((s_vnd_head + 1U) % QUEUE_DEPTH);
    s_vnd_count++;
    start_vnd();
    irq_restore(irq);
    return 0U;
}

uint8_t usbd_comp_send_vnd_priority(const uint8_t report[USBD_COMP_VND_IN_LEN])
{
    uint32_t irq = irq_save();
    if (s_vnd_prio_count >= VND_PRIO_QUEUE_DEPTH) {
        irq_restore(irq);
        return 2U;
    }
    memcpy(s_vnd_prio_q[s_vnd_prio_head], report, USBD_COMP_VND_IN_LEN);
    s_vnd_prio_head = (uint8_t)((s_vnd_prio_head + 1U) % VND_PRIO_QUEUE_DEPTH);
    s_vnd_prio_count++;
    start_vnd();
    irq_restore(irq);
    return 0U;
}

void usbd_comp_sof_hook(void)
{
    uint8_t frame[USBD_COMP_VND_IN_LEN] = {0};
    uint16_t travel[4];
    uint8_t i;
    uint32_t tick_ms;

    /* 8 ms（64 个 SOF）兜底看门狗：若 EP1 仍卡在 busy，丢弃挂起旧报文，
       按当前实时 s_phys[] 重新组包并同步 HID 层 s_last_report，强制刷新给主机。 */
    if (s_kbd_busy != 0U) {
        if (++s_kbd_busy_sofs >= 64U) {
            uint32_t irq = irq_save();
            if (s_kbd_busy != 0U) {
                uint8_t rep[USBD_COMP_KBD_REPORT_LEN];

                usbd_port_in_nak(0x81U);
                s_kbd_busy = 0U;
                s_kbd_busy_sofs = 0U;
                s_kbd_pending_valid = 0U;
                s_kbd_last_tx_valid = 0U;
                g_dbg_kbd_recover++;
                HID_Kbd_PackPhysicalReport(rep);
                HID_Kbd_SyncLastReport(rep);
                memcpy(s_kbd_pending, rep, USBD_COMP_KBD_REPORT_LEN);
                s_kbd_pending_valid = 1U;
                start_kbd();
            }
            irq_restore(irq);
        }
    } else {
        s_kbd_busy_sofs = 0U;
    }
    if (s_vnd_busy != 0U) {
        if (++s_vnd_busy_sofs >= 64U) {
            uint32_t irq = irq_save();
            if (s_vnd_busy != 0U) {
                usbd_port_in_nak(0x82U);
                if (s_vnd_busy_src == VND_BUSY_PRIO) {
                    if (s_vnd_prio_count != 0U) {
                        s_vnd_prio_tail = (uint8_t)((s_vnd_prio_tail + 1U) % VND_PRIO_QUEUE_DEPTH);
                        s_vnd_prio_count--;
                    }
                } else if (s_vnd_busy_src == VND_BUSY_SENSOR) {
                    s_vnd_head = s_vnd_tail = s_vnd_count = 0U;
                }
                s_vnd_busy = 0U;
                s_vnd_busy_src = VND_BUSY_NONE;
                s_vnd_busy_sofs = 0U;
                g_dbg_vnd_recover++;
                start_vnd();
            }
            irq_restore(irq);
        }
    } else {
        s_vnd_busy_sofs = 0U;
    }
    if (s_cons_busy != 0U) {
        if (++s_cons_busy_sofs >= 64U) {
            uint32_t irq = irq_save();
            if (s_cons_busy != 0U) {
                uint8_t bits = HID_Consumer_GetBits();

                usbd_port_in_nak(0x83U);
                s_cons_busy = 0U;
                s_cons_busy_sofs = 0U;
                s_cons_pending_valid = 0U;
                s_cons_last_tx_valid = 0U;
                HID_Consumer_SyncLastBits(bits);
                s_cons_pending = bits;
                s_cons_pending_valid = 1U;
                start_cons();
            }
            irq_restore(irq);
        }
    } else {
        s_cons_busy_sofs = 0U;
    }

    if (s_sensor_stream_enabled == 0U) return;
    ++s_heartbeat_count;
    if (s_heartbeat_count < s_heartbeat_div) return;
    s_heartbeat_count = 0U;
    frame[0] = USBD_COMP_VND_MAGIC0;
    frame[1] = USBD_COMP_VND_MAGIC1;
    frame[2] = USBD_COMP_VND_FORMAT_V6;
    frame[4] = (uint8_t)s_vnd_seq;
    frame[5] = (uint8_t)(s_vnd_seq >> 8);
    frame[6] = (uint8_t)(s_vnd_seq >> 16);
    frame[7] = (uint8_t)(s_vnd_seq >> 24);
    tick_ms = bsp_millis();
    frame[8] = (uint8_t)tick_ms;
    frame[9] = (uint8_t)(tick_ms >> 8);
    frame[10] = (uint8_t)(tick_ms >> 16);
    frame[11] = (uint8_t)(tick_ms >> 24);
    frame[12] = (uint8_t)s_heartbeat_rate_hz;
    frame[13] = (uint8_t)(s_heartbeat_rate_hz >> 8);
    {
        int32_t net = Encoder_GetNetSteps(&g_encoder);
        uint16_t net16;
        if (net > 32767) {
            net = 32767;
        } else if (net < -32768) {
            net = -32768;
        }
        net16 = (uint16_t)(int16_t)net;
        frame[USBD_COMP_VND_OFF_ENC_NET] = (uint8_t)(net16 & 0xFFU);
        frame[USBD_COMP_VND_OFF_ENC_NET + 1U] = (uint8_t)((net16 >> 8) & 0xFFU);
    }
    HID_AdcKeys_GetVendorTravel(travel);
    /* ADC0..3 数据按上位机通道顺序写入帧数组（通道 1..4 ↔ ADC0..3） */
    for (i = 0U; i < 4U; ++i) {
        uint8_t usage = HID_Kbd_GetPhysicalKey(i);
        uint8_t fi = s_slot_frame_index[i];

        frame[USBD_COMP_VND_OFF_KEYS + fi] = usage;
        if (usage != 0U) frame[USBD_COMP_VND_OFF_KEYS_MASK] |= (uint8_t)(1U << fi);

        wr_u16_le(&frame[USBD_COMP_VND_OFF_TRAVEL + fi * 2U], travel[i]);
        wr_u16_le(&frame[USBD_COMP_VND_OFF_PRESS + fi * 2U], HID_AdcKeys_GetSlotThreshold(i, 1U));
        wr_u16_le(&frame[USBD_COMP_VND_OFF_RELEASE + fi * 2U], HID_AdcKeys_GetSlotThreshold(i, 0U));
        wr_u16_le(&frame[USBD_COMP_VND_OFF_RT_RELEASE + fi * 2U], HID_AdcKeys_GetRtReleaseDelta(i));
        wr_u16_le(&frame[USBD_COMP_VND_OFF_RT_PRESS + fi * 2U], HID_AdcKeys_GetRtPressDelta(i));
    }
    /* 编码器旋转/按键固定占用 keys[4]、keys[5] */
    for (i = 4U; i < HID_KBD_PHYSICAL_KEYS; ++i) {
        uint8_t usage = HID_Kbd_GetPhysicalKey(i);
        frame[USBD_COMP_VND_OFF_KEYS + i] = usage;
        if (usage != 0U) frame[USBD_COMP_VND_OFF_KEYS_MASK] |= (uint8_t)(1U << i);
    }
    {
        uint8_t cal_active = 0x0FU; /* 高 4 bit：正在校准的帧下标，0xF=无 */
        uint8_t valid = MagCalib_GetValidMask();
        uint8_t cal_mask = 0U;

        for (i = 0U; i < 4U; ++i) {
            uint8_t fi = s_slot_frame_index[i];

            if ((valid & (uint8_t)(1U << i)) != 0U) cal_mask |= (uint8_t)(1U << fi);
            if (HID_AdcKeys_IsSlotCalibrating(i) != 0U) cal_active = fi;
        }
        frame[USBD_COMP_VND_OFF_CAL] = cal_mask;
        if (HID_AdcKeys_GetRtEnabled() != 0U) frame[USBD_COMP_VND_OFF_CAL] |= 0x80U;
        frame[USBD_COMP_VND_OFF_STATUS] =
            (uint8_t)(MagCalib_GetReportStatus() | (uint8_t)(cal_active << 4));
    }
    s_vnd_seq++;
    (void)usbd_comp_send_vnd_report(frame);
}

void usbd_comp_vnd_out_event(const uint8_t *report, uint16_t len)
{
    uint8_t next;

    if (len > USBD_COMP_VND_OUT_LEN) len = USBD_COMP_VND_OUT_LEN;
    /* USB ISR 入队；队满则丢弃最新帧，避免覆盖尚未解析的命令 */
    next = (uint8_t)((s_vnd_out_head + 1U) % VND_OUT_QUEUE_DEPTH);
    if (next == s_vnd_out_tail) return;
    memcpy(s_vnd_out_q[s_vnd_out_head], report, len);
    s_vnd_out_len_q[s_vnd_out_head] = len;
    s_vnd_out_head = next;
}

uint8_t usbd_comp_take_vnd_out(uint8_t *report, uint16_t max_len, uint16_t *len)
{
    uint16_t n;

    if (s_vnd_out_head == s_vnd_out_tail) return 1U;
    n = (s_vnd_out_len_q[s_vnd_out_tail] < max_len) ? s_vnd_out_len_q[s_vnd_out_tail] : max_len;
    memcpy(report, s_vnd_out_q[s_vnd_out_tail], n);
    *len = n;
    s_vnd_out_tail = (uint8_t)((s_vnd_out_tail + 1U) % VND_OUT_QUEUE_DEPTH);
    return 0U;
}

void usbd_comp_data_in(uint8_t ep)
{
    if ((ep & 0x7FU) == 1U) {
        if (s_kbd_busy != 0U) {
            s_kbd_busy = 0U;
            s_kbd_busy_sofs = 0U;
            g_dbg_kbd_ack++;
        }
        start_kbd();
    } else if ((ep & 0x7FU) == 2U) {
        if (s_vnd_busy != 0U) {
            if (s_vnd_busy_src == VND_BUSY_PRIO) {
                if (s_vnd_prio_count != 0U) {
                    s_vnd_prio_tail = (uint8_t)((s_vnd_prio_tail + 1U) % VND_PRIO_QUEUE_DEPTH);
                    s_vnd_prio_count--;
                }
            } else if (s_vnd_busy_src == VND_BUSY_SENSOR) {
                if (s_vnd_count != 0U) {
                    s_vnd_tail = (uint8_t)((s_vnd_tail + 1U) % QUEUE_DEPTH);
                    s_vnd_count--;
                }
            }
            s_vnd_busy = 0U;
            s_vnd_busy_src = VND_BUSY_NONE;
            s_vnd_busy_sofs = 0U;
        }
        start_vnd();
    } else if ((ep & 0x7FU) == 3U) {
        if (s_cons_busy != 0U) {
            s_cons_busy = 0U;
            s_cons_busy_sofs = 0U;
        }
        start_cons();
    }
}
