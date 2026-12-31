#ifndef USBD_DESC_H
#define USBD_DESC_H

#include <stdint.h>

extern const uint8_t usbd_device_desc[18];
extern const uint8_t usbd_config_desc_hs[91];
extern const uint8_t usbd_kbd_report_desc[45];
extern const uint8_t usbd_vnd_report_desc[24];
extern const uint8_t usbd_consumer_report_desc[27];
extern const uint8_t usbd_device_qualifier_desc[10];
extern const uint8_t usbd_config_desc_other_speed[91];
uint16_t usbd_get_string_desc(uint8_t index, uint8_t *out, uint16_t max_len);

#endif
