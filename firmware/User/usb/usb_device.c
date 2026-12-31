#include "usb_device.h"
#include "usbd_comp_kbd_comm.h"
#include "usbd_port.h"
static volatile uint8_t s_configured;

void usb_device_init(void)
{
    usbd_comp_init();
    s_configured = 0U;
    usbd_port_init();
}

void usb_device_irq_handler(void)
{
    usbd_port_irq();
}

uint8_t usb_device_send(uint8_t ep, const uint8_t *data, uint16_t len)
{
    return usbd_port_transmit(ep, data, len);
}

void usb_device_sof_hook(void)
{
    if (s_configured != 0U) usbd_comp_sof_hook();
}

uint8_t usb_device_is_configured(void)
{
    return s_configured;
}

void usb_device_debug_on_bus_reset(void)
{
    s_configured = 0U;
}

void usb_device_debug_on_setup(const uint8_t setup[8])
{
    (void)setup;
}

void usb_device_debug_on_configured(uint8_t configured)
{
    s_configured = configured ? 1U : 0U;
}

void usb_device_debug_poll(void)
{
    /* USB protocol activity is intentionally silent on UART. */
}

void usb_device_debug_on_in(void)
{
}

void usb_device_debug_on_out(void)
{
}

void usb_device_debug_on_suspend(void)
{
}
