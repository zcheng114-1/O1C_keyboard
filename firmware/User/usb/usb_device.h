#ifndef USB_DEVICE_H
#define USB_DEVICE_H

#include <stdint.h>

void usb_device_init(void);
void usb_device_irq_handler(void);
uint8_t usb_device_send(uint8_t ep, const uint8_t *data, uint16_t len);
void usb_device_sof_hook(void);
void usb_device_debug_poll(void);
void usb_device_debug_on_bus_reset(void);
void usb_device_debug_on_setup(const uint8_t setup[8]);
void usb_device_debug_on_configured(uint8_t configured);
void usb_device_debug_on_in(void);
void usb_device_debug_on_out(void);
void usb_device_debug_on_suspend(void);
uint8_t usb_device_is_configured(void);

#endif
