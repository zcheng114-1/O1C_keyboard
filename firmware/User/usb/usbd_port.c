#include "usbd_port.h"
#include "ch32v30x.h"
#include "ch32v30x_misc.h"
#include "ch32v30x_rcc.h"
#include "ch32v30x_usb.h"
#include "hid_keyboard_api.h"
#include "usbd_comp_kbd_comm.h"
#include "usbd_desc.h"
#include "usb_device.h"

static uint8_t s_ep0_buf[64] __attribute__((aligned(4)));
static uint8_t s_ep0_tx_buf[256] __attribute__((aligned(4)));
static uint8_t s_ep1_buf[64] __attribute__((aligned(4)));
static uint8_t s_ep2_in_buf[64] __attribute__((aligned(4)));
static uint8_t s_ep2_out_buf[64] __attribute__((aligned(4)));
static uint8_t s_ep3_buf[8] __attribute__((aligned(4)));
static uint16_t s_ep0_tx_total;
static uint16_t s_ep0_tx_sent;
static uint8_t s_ep0_tx_active;
static uint8_t s_ep0_address_pending;
static uint8_t s_configuration_value;
static uint8_t s_interface_alt[3];
static uint8_t s_hid_idle[3];
static uint8_t s_hid_protocol[3] = {1U, 1U, 1U};
static volatile uint8_t s_ep1_armed;
static volatile uint8_t s_ep1_armed_tog;
static volatile uint8_t s_ep2_armed;
static volatile uint8_t s_ep2_armed_tog;
static volatile uint8_t s_ep3_armed;
static volatile uint8_t s_ep3_armed_tog;
static volatile uint32_t s_tr_count;
volatile uint32_t g_dbg_ep1_tog_catch;
volatile uint32_t g_dbg_ep2_tog_catch;
volatile uint32_t g_dbg_ep3_tog_catch;
static volatile uint8_t s_last_tr_int_st;
static volatile uint8_t s_rst_mis;
static volatile uint8_t s_rst_speed;

static uint32_t dma_addr(const void *p);
static void ep0_send(const uint8_t *data, uint16_t len);

static uint16_t rd16(const uint8_t *p)
{
    return (uint16_t)p[0] | ((uint16_t)p[1] << 8);
}

static void ep0_send_u8(uint8_t value, uint16_t length)
{
    s_ep0_tx_buf[0] = value;
    ep0_send(s_ep0_tx_buf, length > 0U ? 1U : 0U);
}

static void ep0_send_hid_descriptor(uint8_t interface_number, uint16_t length)
{
    const uint8_t *desc;
    uint16_t desc_len = 9U;

    /* Configuration layout: interface 0 HID descriptor at 18, interface 1
       HID descriptor at 43, interface 2 (Consumer Control) HID descriptor at 75. */
    if (interface_number == 0U) {
        desc = &usbd_config_desc_hs[18];
    } else if (interface_number == 1U) {
        desc = &usbd_config_desc_hs[43];
    } else if (interface_number == 2U) {
        desc = &usbd_config_desc_hs[75];
    } else {
        USBHSD->UEP0_TX_CTRL = (USBHSD->UEP0_TX_CTRL & ~USBHS_UEP_T_RES_MASK) |
                               USBHS_UEP_T_RES_STALL;
        return;
    }
    ep0_send(desc, desc_len < length ? desc_len : length);
}

static void ep0_load_tx_packet(void)
{
    uint16_t remaining;
    uint16_t packet_len;
    uint16_t i;

    if (s_ep0_tx_sent > s_ep0_tx_total) {
        s_ep0_tx_sent = s_ep0_tx_total;
    }
    remaining = (uint16_t)(s_ep0_tx_total - s_ep0_tx_sent);
    packet_len = (remaining > 64U) ? 64U : remaining;

    /* EP0 has one DMA address shared by SETUP, RX and TX.  Copy the next
       packet into that buffer; never point UEP0_DMA at the software staging
       buffer. */
    for (i = 0U; i < packet_len; ++i) {
        s_ep0_buf[i] = s_ep0_tx_buf[s_ep0_tx_sent + i];
    }
    USBHSD->UEP0_DMA = dma_addr(s_ep0_buf);
    USBHSD->UEP0_TX_LEN = packet_len;
    USBHSD->UEP0_TX_CTRL = (USBHSD->UEP0_TX_CTRL &
                            ~(USBHS_UEP_T_RES_MASK | USBHS_UEP_T_TOG_MASK)) |
                           ((((s_ep0_tx_sent >> 6) & 1U) != 0U) ?
                            USBHS_UEP_T_TOG_DATA0 : USBHS_UEP_T_TOG_DATA1) |
                           USBHS_UEP_T_RES_ACK;
}

static void ep0_update_bus_mode(void)
{
    if ((s_configuration_value != 0U) && (s_ep0_tx_active == 0U)) {
        /* 已枚举且无 EP0 IN 传输：关闭 INT_BUSY 以避免 8 kHz SOF 锁死 EP1/EP2，开启 SOF 遥测 */
        USBHSD->CONTROL &= (uint8_t)~USBHS_UC_INT_BUSY;
        USBHSD->INT_EN |= USBHS_UIE_SOF_ACT;
    } else {
        /* 枚举阶段或 EP0 多包 IN 传输期间：开启 INT_BUSY 自动 NAK 保护相邻包切换，关闭 SOF */
        USBHSD->INT_EN &= (uint8_t)~USBHS_UIE_SOF_ACT;
        USBHSD->CONTROL |= USBHS_UC_INT_BUSY;
    }
}

static void ep0_send(const uint8_t *data, uint16_t len)
{
    uint16_t i;
    if (len > sizeof(s_ep0_tx_buf)) len = sizeof(s_ep0_tx_buf);
    if (data != 0) {
        for (i = 0U; i < len; ++i) s_ep0_tx_buf[i] = data[i];
    }
    s_ep0_tx_total = len;
    s_ep0_tx_sent = 0U;
    s_ep0_tx_active = 1U;
    ep0_update_bus_mode();
    /* Every control transfer starts a fresh DATA1 IN stage.  The WCH USBHS
       device examples manage this bit in software; do not use TOG_AUTO. */
    USBHSD->UEP0_TX_CTRL = (USBHSD->UEP0_TX_CTRL &
                            ~(USBHS_UEP_T_RES_MASK | USBHS_UEP_T_TOG_MASK)) |
                           USBHS_UEP_T_TOG_DATA1 |
                           USBHS_UEP_T_RES_NAK;
    /* For a control transfer the status packet is always DATA1, regardless
       of how many DATA packets were sent in the preceding stage. */
    USBHSD->UEP0_RX_CTRL = (USBHSD->UEP0_RX_CTRL &
                            ~(USBHS_UEP_R_RES_MASK | USBHS_UEP_R_TOG_MASK)) |
                           USBHS_UEP_R_TOG_DATA1 | USBHS_UEP_R_RES_ACK;
    ep0_load_tx_packet();
}

static void ep0_send_status(void)
{
    ep0_send(s_ep0_tx_buf, 0U);
}

static void handle_setup(void)
{
    uint8_t bm = s_ep0_buf[0];
    uint8_t req = s_ep0_buf[1];
    uint16_t value = rd16(&s_ep0_buf[2]);
    uint16_t index = rd16(&s_ep0_buf[4]);
    uint16_t length = rd16(&s_ep0_buf[6]);
    const uint8_t *desc = 0;
    uint16_t desc_len = 0U;
    uint8_t strings[64];

    usb_device_debug_on_setup(s_ep0_buf);
    /* SETUP always starts a new control transfer and returns EP0 DMA to the
       dedicated SETUP buffer after the previous IN transfer. */
    USBHSD->UEP0_DMA = dma_addr(s_ep0_buf);
    s_ep0_tx_active = 0U;
    ep0_update_bus_mode();
    USBHSD->UEP0_TX_CTRL = (USBHSD->UEP0_TX_CTRL &
                            ~(USBHS_UEP_T_RES_MASK | USBHS_UEP_T_TOG_MASK)) |
                           USBHS_UEP_T_TOG_DATA1 | USBHS_UEP_T_RES_NAK;
    USBHSD->UEP0_RX_CTRL = (USBHSD->UEP0_RX_CTRL &
                            ~(USBHS_UEP_R_RES_MASK | USBHS_UEP_R_TOG_MASK)) |
                           USBHS_UEP_R_TOG_DATA1 | USBHS_UEP_R_RES_ACK;

    if (req == 0x06U && (bm & 0x80U) != 0U) {
        switch ((uint8_t)(value >> 8)) {
        case 0x01U: desc = usbd_device_desc; desc_len = sizeof(usbd_device_desc); break;
        case 0x02U: desc = usbd_config_desc_hs; desc_len = sizeof(usbd_config_desc_hs); break;
        case 0x06U: desc = usbd_device_qualifier_desc; desc_len = sizeof(usbd_device_qualifier_desc); break;
        case 0x07U: desc = usbd_config_desc_other_speed; desc_len = sizeof(usbd_config_desc_other_speed); break;
        case 0x22U:
            if ((index & 0xFFU) == 0U) { desc = usbd_kbd_report_desc; desc_len = sizeof(usbd_kbd_report_desc); }
            else if ((index & 0xFFU) == 1U) { desc = usbd_vnd_report_desc; desc_len = sizeof(usbd_vnd_report_desc); }
            else if ((index & 0xFFU) == 2U) { desc = usbd_consumer_report_desc; desc_len = sizeof(usbd_consumer_report_desc); }
            break;
        case 0x03U:
            desc_len = usbd_get_string_desc((uint8_t)value, strings, sizeof(strings));
            ep0_send(strings, desc_len < length ? desc_len : length);
            return;
        case 0x21U:
            ep0_send_hid_descriptor((uint8_t)index, length);
            return;
        default: break;
        }
        if (desc == 0) goto stall;
        ep0_send(desc, desc_len < length ? desc_len : length);
        return;
    }
    if (req == 0x05U && (bm & 0x80U) == 0U) {
        s_ep0_address_pending = (uint8_t)(value & 0x7FU);
        ep0_send_status();
        return;
    }
    if (req == 0x09U && (bm & 0x80U) == 0U) {
        s_configuration_value = (uint8_t)(value & 0xFFU);
        usb_device_debug_on_configured((uint8_t)(value != 0U));
        if (value != 0U) {
            s_ep1_armed = 0U;
            s_ep1_armed_tog = 0U;
            s_ep2_armed = 0U;
            s_ep2_armed_tog = 0U;
            s_ep3_armed = 0U;
            s_ep3_armed_tog = 0U;
            USBHSD->UEP1_TX_CTRL = USBHS_UEP_T_TOG_AUTO | USBHS_UEP_T_RES_NAK;
            USBHSD->UEP2_TX_CTRL = USBHS_UEP_T_TOG_AUTO | USBHS_UEP_T_RES_NAK;
            USBHSD->UEP2_RX_CTRL = USBHS_UEP_R_TOG_DATA0 | USBHS_UEP_R_RES_ACK;
            USBHSD->UEP3_TX_CTRL = USBHS_UEP_T_TOG_AUTO | USBHS_UEP_T_RES_NAK;
            usbd_comp_configured();
        }
        ep0_send_status();
        return;
    }
    if (req == 0x08U && (bm & 0x80U) != 0U) {
        s_ep0_tx_buf[0] = s_configuration_value;
        ep0_send(s_ep0_tx_buf, length > 1U ? 1U : length);
        return;
    }
    if (req == 0x00U && (bm & 0x80U) != 0U) {
        s_ep0_tx_buf[0] = 0U; s_ep0_tx_buf[1] = 0U;
        ep0_send(s_ep0_tx_buf, length > 2U ? 2U : length);
        return;
    }
    if (req == 0x0AU && (bm & 0x80U) != 0U) {
        uint8_t interface_number = (uint8_t)(index & 0xFFU);
        if (interface_number > 2U) goto stall;
        s_ep0_tx_buf[0] = s_interface_alt[interface_number];
        ep0_send(s_ep0_tx_buf, length > 1U ? 1U : length);
        return;
    }
    if (req == 0x0BU && (bm & 0x80U) == 0U) {
        uint8_t interface_number = (uint8_t)(index & 0xFFU);
        if (interface_number > 2U || value != 0U) goto stall;
        s_interface_alt[interface_number] = 0U;
        ep0_send_status();
        return;
    }
    if ((bm & 0x60U) == 0x20U) {
        uint8_t interface_number = (uint8_t)(index & 0xFFU);
        if (interface_number > 2U) goto stall;
        if (req == 0x01U && (bm & 0x80U) != 0U) {
            uint16_t report_len = (interface_number == 0U) ? 8U : ((interface_number == 2U) ? 1U : 64U);
            if (length < report_len) report_len = length;
            for (uint16_t i = 0U; i < report_len; ++i) s_ep0_tx_buf[i] = 0U;
            ep0_send(s_ep0_tx_buf, report_len);
            return;
        }
        if (req == 0x02U && (bm & 0x80U) != 0U) {
            ep0_send_u8(s_hid_idle[interface_number], length);
            return;
        }
        if (req == 0x03U && (bm & 0x80U) != 0U) {
            ep0_send_u8(s_hid_protocol[interface_number], length);
            return;
        }
        if (req == 0x0AU && (bm & 0x80U) == 0U) {
            s_hid_idle[interface_number] = (uint8_t)(value >> 8);
            ep0_send_status();
            return;
        }
        if (req == 0x0BU && (bm & 0x80U) == 0U) {
            s_hid_protocol[interface_number] = (uint8_t)(value & 0xFFU);
            ep0_send_status();
            return;
        }
    }
    if (bm == 0x02U && req == 0x01U && value == 0x00U) {
        if ((index & 0xFFU) == 0x81U) {
            s_ep1_armed = 0U;
            s_ep1_armed_tog = 0U;
            USBHSD->UEP1_TX_CTRL = USBHS_UEP_T_TOG_AUTO | USBHS_UEP_T_RES_NAK;
        } else if ((index & 0xFFU) == 0x82U) {
            s_ep2_armed = 0U;
            s_ep2_armed_tog = 0U;
            USBHSD->UEP2_TX_CTRL = USBHS_UEP_T_TOG_AUTO | USBHS_UEP_T_RES_NAK;
        } else if ((index & 0xFFU) == 0x02U) {
            USBHSD->UEP2_RX_CTRL = USBHS_UEP_R_TOG_DATA0 | USBHS_UEP_R_RES_ACK;
        } else if ((index & 0xFFU) == 0x83U) {
            s_ep3_armed = 0U;
            s_ep3_armed_tog = 0U;
            USBHSD->UEP3_TX_CTRL = USBHS_UEP_T_TOG_AUTO | USBHS_UEP_T_RES_NAK;
        }
        ep0_send_status();
        return;
    }
    if ((bm & 0x60U) == 0U &&
        (req == 0x01U || req == 0x03U || req == 0x0BU || req == 0x0AU)) {
        /* Standard feature/interface requests with no data stage. */
        ep0_send_status();
        return;
    }
stall:
    USBHSD->UEP0_TX_CTRL = (USBHSD->UEP0_TX_CTRL & ~USBHS_UEP_T_RES_MASK) |
                           USBHS_UEP_T_RES_STALL;
}

static uint32_t dma_addr(const void *p)
{
    return (uint32_t)(uintptr_t)p & USBHS_UEPn_TX_DMA;
}

static void setup_endpoints(void)
{
    USBHSD->ENDP_CONFIG = USBHS_UEP0_R_EN | USBHS_UEP0_T_EN |
                          USBHS_UEP1_T_EN | USBHS_UEP2_T_EN | USBHS_UEP2_R_EN |
                          USBHS_UEP3_T_EN;
    USBHSD->ENDP_TYPE = 0U;
    USBHSD->BUF_MODE = 0U;
    USBHSD->UEP0_MAX_LEN = 64U;
    USBHSD->UEP1_MAX_LEN = 64U;
    USBHSD->UEP2_MAX_LEN = 64U;
    USBHSD->UEP3_MAX_LEN = 8U;

    USBHSD->UEP0_DMA = dma_addr(s_ep0_buf);
    USBHSD->UEP1_TX_DMA = dma_addr(s_ep1_buf);
    USBHSD->UEP2_TX_DMA = dma_addr(s_ep2_in_buf);
    USBHSD->UEP2_RX_DMA = dma_addr(s_ep2_out_buf);
    USBHSD->UEP3_TX_DMA = dma_addr(s_ep3_buf);
    USBHSD->UEP0_TX_CTRL = USBHS_UEP_T_TOG_DATA1 |
                           USBHS_UEP_T_RES_NAK;
    /* After bus reset the next SETUP packet is DATA0.  The setup handler
       re-arms DATA1 for the control data/status stage. */
    USBHSD->UEP0_RX_CTRL = USBHS_UEP_R_TOG_DATA0 |
                           USBHS_UEP_R_RES_ACK;
    s_ep1_armed = 0U;
    s_ep1_armed_tog = 0U;
    s_ep2_armed = 0U;
    s_ep2_armed_tog = 0U;
    s_ep3_armed = 0U;
    s_ep3_armed_tog = 0U;
    USBHSD->UEP1_TX_LEN = 0U;
    USBHSD->UEP2_TX_LEN = 0U;
    USBHSD->UEP3_TX_LEN = 0U;
    USBHSD->UEP1_TX_CTRL = USBHS_UEP_T_TOG_AUTO |
                           USBHS_UEP_T_RES_NAK;
    USBHSD->UEP2_TX_CTRL = USBHS_UEP_T_TOG_AUTO |
                           USBHS_UEP_T_RES_NAK;
    USBHSD->UEP2_RX_CTRL = USBHS_UEP_R_TOG_DATA0 |
                           USBHS_UEP_R_RES_ACK;
    USBHSD->UEP3_TX_CTRL = USBHS_UEP_T_TOG_AUTO |
                           USBHS_UEP_T_RES_NAK;
}

void usbd_port_init(void)
{
    NVIC_InitTypeDef nvic;
    RCC_AHBPeriphClockCmd(RCC_AHBPeriph_USBHS, ENABLE);
    /* CLR_ALL and RESET_SIE are command bits.  They must not remain set in
       the normal run-state CONTROL value. */
    USBHSD->CONTROL = USBHS_UC_CLR_ALL | USBHS_UC_RESET_SIE;
    for (volatile uint32_t delay = 0U; delay < 1000U; ++delay) { __NOP(); }
    USBHSD->CONTROL = 0U;
    /* Keep the internal PHY out of suspend.  Do not set bit 0 here: in the
       shared USBHS host-control register it is the host BUS_RESET command. */
    USBHSD->HOST_CTRL = USBHS_UH_PHY_SUSPENDM;
    USBHSD->CONTROL = USBHS_UC_DMA_EN |
                      USBHS_UC_INT_BUSY |
                      USBHS_UC_SPEED_HIGH;
    setup_endpoints();
    USBHSD->DEV_AD = 0U;
    s_configuration_value = 0U;
    s_interface_alt[0] = 0U;
    s_interface_alt[1] = 0U;
    s_interface_alt[2] = 0U;
    s_ep0_address_pending = 0xFFU;
    USBHSD->INT_FG = 0xFFU;
    /* 枚举阶段关闭 UIE_SOF_ACT，避免 125 us SOF 覆盖 EP0 多包 IN 完成时的 INT_ST；
       SET_CONFIGURATION 完成后由 ep0_update_sof_irq() 自动开启 SOF 中断。 */
    USBHSD->INT_EN = USBHS_UIE_TRANSFER | USBHS_UIE_SETUP_ACT |
                     USBHS_UIE_BUS_RST;
    nvic.NVIC_IRQChannel = USBHS_IRQn;
    nvic.NVIC_IRQChannelPreemptionPriority = 1U;
    nvic.NVIC_IRQChannelSubPriority = 0U;
    nvic.NVIC_IRQChannelCmd = ENABLE;
    NVIC_Init(&nvic);
    USBHSD->CONTROL |= USBHS_UC_DEV_PU_EN;
}

static void ep0_in_complete(void)
{
    uint16_t packet_len;

    if (s_ep0_tx_active == 0U) return;
    packet_len = (s_ep0_tx_total - s_ep0_tx_sent > 64U) ?
                 64U : (uint16_t)(s_ep0_tx_total - s_ep0_tx_sent);
    s_ep0_tx_sent = (uint16_t)(s_ep0_tx_sent + packet_len);
    if (s_ep0_tx_sent < s_ep0_tx_total) {
        ep0_load_tx_packet();
    } else {
        s_ep0_tx_active = 0U;
        /* The control status OUT packet is DATA1. */
        USBHSD->UEP0_RX_CTRL = (USBHSD->UEP0_RX_CTRL &
                                ~USBHS_UEP_R_TOG_MASK) |
                               USBHS_UEP_R_TOG_DATA1;
        if (s_ep0_address_pending != 0xFFU) {
            USBHSD->DEV_AD = s_ep0_address_pending;
            s_ep0_address_pending = 0xFFU;
        }
        USBHSD->UEP0_DMA = dma_addr(s_ep0_buf);
        USBHSD->UEP0_TX_CTRL = (USBHSD->UEP0_TX_CTRL & ~USBHS_UEP_T_RES_MASK) |
                               USBHS_UEP_T_RES_NAK;
        ep0_update_bus_mode();
    }
}

uint8_t usbd_port_transmit(uint8_t ep, const uint8_t *data, uint16_t len)
{
    uint8_t i;
    uint8_t ep_num = (uint8_t)(ep & 0x7FU);
    if (ep_num == 1U) {
        uint8_t ctrl = USBHSD->UEP1_TX_CTRL;
        if (len > 64U) return 1U;
        for (i = 0U; i < len; ++i) s_ep1_buf[i] = data[i];
        USBHSD->UEP1_TX_LEN = len;
        s_ep1_armed_tog = (uint8_t)(ctrl & USBHS_UEP_T_TOG_MASK);
        s_ep1_armed = 1U;
        USBHSD->UEP1_TX_CTRL = (ctrl & ~USBHS_UEP_T_RES_MASK) |
                               USBHS_UEP_T_RES_ACK;
        return 0U;
    }
    if (ep_num == 2U) {
        uint8_t ctrl = USBHSD->UEP2_TX_CTRL;
        if (len > 64U) return 1U;
        for (i = 0U; i < len; ++i) s_ep2_in_buf[i] = data[i];
        USBHSD->UEP2_TX_LEN = len;
        s_ep2_armed_tog = (uint8_t)(ctrl & USBHS_UEP_T_TOG_MASK);
        s_ep2_armed = 1U;
        USBHSD->UEP2_TX_CTRL = (ctrl & ~USBHS_UEP_T_RES_MASK) |
                               USBHS_UEP_T_RES_ACK;
        return 0U;
    }
    if (ep_num == 3U) {
        uint8_t ctrl = USBHSD->UEP3_TX_CTRL;
        if (len > 8U) return 1U;
        for (i = 0U; i < len; ++i) s_ep3_buf[i] = data[i];
        USBHSD->UEP3_TX_LEN = len;
        s_ep3_armed_tog = (uint8_t)(ctrl & USBHS_UEP_T_TOG_MASK);
        s_ep3_armed = 1U;
        USBHSD->UEP3_TX_CTRL = (ctrl & ~USBHS_UEP_T_RES_MASK) |
                               USBHS_UEP_T_RES_ACK;
        return 0U;
    }
    return 1U;
}

uint16_t usbd_port_read_out(uint8_t ep, uint8_t *data, uint16_t max_len)
{
    uint16_t i;
    uint16_t len = USBHSD->RX_LEN;
    if (ep != 2U || len > max_len) len = max_len;
    for (i = 0U; i < len; ++i) data[i] = s_ep2_out_buf[i];
    USBHSD->UEP2_RX_CTRL ^= USBHS_UEP_R_TOG_DATA1;
    USBHSD->UEP2_RX_CTRL = (USBHSD->UEP2_RX_CTRL & ~USBHS_UEP_R_RES_MASK) |
                           USBHS_UEP_R_RES_ACK;
    return len;
}

void usbd_port_in_nak(uint8_t ep)
{
    if ((ep & 0x7FU) == 1U) {
        USBHSD->UEP1_TX_CTRL = (USBHSD->UEP1_TX_CTRL & ~USBHS_UEP_T_RES_MASK) |
                               USBHS_UEP_T_RES_NAK;
        s_ep1_armed = 0U;
    } else if ((ep & 0x7FU) == 2U) {
        USBHSD->UEP2_TX_CTRL = (USBHSD->UEP2_TX_CTRL & ~USBHS_UEP_T_RES_MASK) |
                               USBHS_UEP_T_RES_NAK;
        s_ep2_armed = 0U;
    } else if ((ep & 0x7FU) == 3U) {
        USBHSD->UEP3_TX_CTRL = (USBHSD->UEP3_TX_CTRL & ~USBHS_UEP_T_RES_MASK) |
                               USBHS_UEP_T_RES_NAK;
        s_ep3_armed = 0U;
    }
}

void usbd_port_irq(void)
{
    uint8_t flags = USBHSD->INT_FG;

    if ((flags & USBHS_UIF_TRANSFER) != 0U) {
        uint8_t int_st = USBHSD->INT_ST;
        uint8_t token = (uint8_t)(int_st & USBHS_UIS_TOKEN_MASK);
        uint8_t ep = (uint8_t)(int_st & USBHS_UIS_ENDP_MASK);
        uint8_t ep1_done = (token == USBHS_UIS_TOKEN_IN && ep == 1U) ? 1U : 0U;
        uint8_t ep2_done = (token == USBHS_UIS_TOKEN_IN && ep == 2U) ? 1U : 0U;
        uint8_t ep3_done = (token == USBHS_UIS_TOKEN_IN && ep == 3U) ? 1U : 0U;
        uint8_t transaction_ok = 0U;
        ++s_tr_count;
        s_last_tr_int_st = int_st;
        /* TOG_AUTO 下，只要主机 ACK 取走 IN 包，硬件会立即翻转 UEPn_TX_CTRL 的 TOG 位。
           若本次 INT_ST 被 SOF 或另一端点覆盖，凭 TOG 变化同样能立刻检出 IN 完成并切回 NAK，
           彻底杜绝“完成事件被吃掉导致硬件一直重发旧缓冲区”。 */
        if ((ep1_done == 0U) && (s_ep1_armed != 0U) &&
            ((USBHSD->UEP1_TX_CTRL & USBHS_UEP_T_TOG_MASK) != s_ep1_armed_tog)) {
            ep1_done = 1U;
            g_dbg_ep1_tog_catch++;
        }
        if ((ep2_done == 0U) && (s_ep2_armed != 0U) &&
            ((USBHSD->UEP2_TX_CTRL & USBHS_UEP_T_TOG_MASK) != s_ep2_armed_tog)) {
            ep2_done = 1U;
            g_dbg_ep2_tog_catch++;
        }
        if ((ep3_done == 0U) && (s_ep3_armed != 0U) &&
            ((USBHSD->UEP3_TX_CTRL & USBHS_UEP_T_TOG_MASK) != s_ep3_armed_tog)) {
            ep3_done = 1U;
            g_dbg_ep3_tog_catch++;
        }
        if (ep1_done != 0U) {
            usbd_port_in_nak(1U);
        }
        if (ep2_done != 0U) {
            usbd_port_in_nak(2U);
        }
        if (ep3_done != 0U) {
            usbd_port_in_nak(3U);
        }
        /* EP0 IN 必须在清 UIF_TRANSFER 之前先切 NAK 并装载下一包，
           配合枚举期 INT_BUSY 彻底杜绝高速主机在换包间隙取走旧数据包。 */
        if (token == USBHS_UIS_TOKEN_IN && ep == 0U) {
            USBHSD->UEP0_TX_CTRL = (USBHSD->UEP0_TX_CTRL & ~USBHS_UEP_T_RES_MASK) |
                                   USBHS_UEP_T_RES_NAK;
            ep0_in_complete();
            transaction_ok = 1U;
        }
        USBHSD->INT_FG = USBHS_UIF_TRANSFER;
        if (ep1_done != 0U) {
            usbd_comp_data_in(1U);
            transaction_ok = 1U;
        }
        if (ep2_done != 0U) {
            usbd_comp_data_in(2U);
            transaction_ok = 1U;
        }
        if (ep3_done != 0U) {
            usbd_comp_data_in(3U);
            transaction_ok = 1U;
        }
        if (token == USBHS_UIS_TOKEN_SOF) {
            usb_device_sof_hook();
        } else if (token == USBHS_UIS_TOKEN_OUT && ep == 2U) {
            uint8_t out[USBD_COMP_VND_OUT_LEN];
            uint16_t len = usbd_port_read_out(2U, out, sizeof(out));
            if (len != 0U) usbd_comp_vnd_out_event(out, len);
            usb_device_debug_on_out();
        }
        if (transaction_ok != 0U) usb_device_debug_on_in();
        if (usb_device_is_configured() != 0U) {
            HID_Kbd_FlushIfDirty();
            HID_Consumer_FlushIfDirty();
        }
    } else if ((flags & USBHS_UIF_SETUP_ACT) != 0U) {
        handle_setup();
        USBHSD->INT_FG = USBHS_UIF_SETUP_ACT;
    } else if ((flags & USBHS_UIF_BUS_RST) != 0U) {
        USBHSD->DEV_AD = 0U;
        s_ep0_address_pending = 0xFFU;
        s_configuration_value = 0U;
        s_interface_alt[0] = 0U;
        s_interface_alt[1] = 0U;
        s_interface_alt[2] = 0U;
        s_ep0_tx_active = 0U;
        ep0_update_bus_mode();
        setup_endpoints();
        s_rst_mis = USBHSD->MIS_ST;
        s_rst_speed = USBHSD->SPEED_TYPE;
        usb_device_debug_on_bus_reset();
        USBHSD->INT_FG = USBHS_UIF_BUS_RST;
    } else if ((flags & USBHS_UIF_SUSPEND) != 0U) {
        USBHSD->INT_FG = USBHS_UIF_SUSPEND;
        usb_device_debug_on_suspend();
    } else {
        USBHSD->INT_FG = flags;
    }
    if ((USBHSD->INT_FG & USBHS_UIF_SUSPEND) != 0U) {
        USBHSD->INT_FG = USBHS_UIF_SUSPEND;
    }
}

void usbd_port_debug_snapshot(uint8_t *control, uint8_t *int_en,
                              uint8_t *int_fg, uint8_t *int_st,
                              uint8_t *mis_st, uint8_t *speed_type,
                              uint8_t *dev_addr)
{
    if (control != 0) *control = USBHSD->CONTROL;
    if (int_en != 0) *int_en = USBHSD->INT_EN;
    if (int_fg != 0) *int_fg = USBHSD->INT_FG;
    if (int_st != 0) *int_st = USBHSD->INT_ST;
    if (mis_st != 0) *mis_st = USBHSD->MIS_ST;
    if (speed_type != 0) *speed_type = USBHSD->SPEED_TYPE;
    if (dev_addr != 0) *dev_addr = USBHSD->DEV_AD;
}

void usbd_port_debug_stats(uint32_t *tr, uint8_t *int_st, uint8_t *mis_st,
                           uint8_t *speed_type, uint16_t *ep0_total,
                           uint16_t *ep0_sent)
{
    if (tr != 0) *tr = s_tr_count;
    if (int_st != 0) *int_st = s_last_tr_int_st;
    if (mis_st != 0) *mis_st = s_rst_mis;
    if (speed_type != 0) *speed_type = USBHSD->SPEED_TYPE;
    if (ep0_total != 0) *ep0_total = s_ep0_tx_total;
    if (ep0_sent != 0) *ep0_sent = s_ep0_tx_sent;
}
