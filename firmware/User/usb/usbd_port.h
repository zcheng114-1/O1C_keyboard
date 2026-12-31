#ifndef USBD_PORT_H
#define USBD_PORT_H

#include <stdint.h>
void usbd_port_init(void);
void usbd_port_irq(void);
uint8_t usbd_port_transmit(uint8_t ep, const uint8_t *data, uint16_t len);
uint16_t usbd_port_read_out(uint8_t ep, uint8_t *data, uint16_t max_len);
void usbd_port_in_nak(uint8_t ep);
void usbd_port_debug_snapshot(uint8_t *control, uint8_t *int_en,
                              uint8_t *int_fg, uint8_t *int_st,
                              uint8_t *mis_st, uint8_t *speed_type,
                              uint8_t *dev_addr);
void usbd_port_debug_stats(uint32_t *tr, uint8_t *int_st, uint8_t *mis_st,
                           uint8_t *speed_type, uint16_t *ep0_total,
                           uint16_t *ep0_sent);

#endif
