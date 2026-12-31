#ifndef USBD_COMP_KBD_COMM_H
#define USBD_COMP_KBD_COMM_H

#include <stdint.h>

#define USBD_COMP_KBD_REPORT_LEN 8U
#define USBD_COMP_VND_IN_LEN 64U
#define USBD_COMP_VND_OUT_LEN 64U
#define USBD_COMP_VND_MAGIC0 0x4FU
#define USBD_COMP_VND_MAGIC1 0x55U
#define USBD_COMP_VND_FORMAT_V6 0x06U
#define USBD_COMP_VND_MD_MAGIC0 0x4DU
#define USBD_COMP_VND_MD_MAGIC1 0x44U
#define USBD_COMP_VND_MD_VERSION 0x01U
#define USBD_COMP_VND_MD_HDR_LEN 16U
#define USBD_COMP_VND_MD_MAX_PAYLOAD 48U
#define USBD_COMP_VND_OUT_QUEUE_USABLE 7U
#define USBD_COMP_VND_OFF_KEYS_MASK 3U
#define USBD_COMP_VND_OFF_SEQ 4U
#define USBD_COMP_VND_OFF_TICK_MS 8U
#define USBD_COMP_VND_OFF_RATE_HZ 12U
#define USBD_COMP_VND_OFF_ENC_NET 14U
#define USBD_COMP_VND_OFF_KEYS 16U
#define USBD_COMP_VND_OFF_CAL 22U
#define USBD_COMP_VND_OFF_STATUS 23U
#define USBD_COMP_VND_OFF_TRAVEL 24U
#define USBD_COMP_VND_OFF_PRESS 32U
#define USBD_COMP_VND_OFF_RELEASE 40U
#define USBD_COMP_VND_OFF_RT_RELEASE 48U
#define USBD_COMP_VND_OFF_RT_PRESS 56U

#define USBD_COMP_HEARTBEAT_RATE_1K_HZ 1000U
#define USBD_COMP_HEARTBEAT_RATE_8K_HZ 8000U

void usbd_comp_init(void);
void usbd_comp_configured(void);
uint8_t usbd_comp_send_kbd_report(const uint8_t report[USBD_COMP_KBD_REPORT_LEN]);
uint8_t usbd_comp_send_consumer_report(uint8_t bits);
uint8_t usbd_comp_send_vnd_report(const uint8_t report[USBD_COMP_VND_IN_LEN]);
uint8_t usbd_comp_send_vnd_priority(const uint8_t report[USBD_COMP_VND_IN_LEN]);
void usbd_comp_set_sensor_stream_enabled(uint8_t enabled);
uint8_t usbd_comp_get_sensor_stream_enabled(void);
void usbd_comp_sof_hook(void);
void usbd_comp_set_heartbeat_rate_hz(uint16_t rate_hz);
uint16_t usbd_comp_get_heartbeat_rate_hz(void);
void usbd_comp_vnd_out_event(const uint8_t *report, uint16_t len);
uint8_t usbd_comp_take_vnd_out(uint8_t *report, uint16_t max_len, uint16_t *len);
void usbd_comp_data_in(uint8_t ep);

#endif
