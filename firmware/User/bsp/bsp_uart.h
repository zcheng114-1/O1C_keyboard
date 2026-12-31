#ifndef BSP_UART_H
#define BSP_UART_H
#include <stdint.h>
void bsp_uart1_init(uint32_t baudrate);
void bsp_uart1_write(const uint8_t *data, uint16_t length);
void bsp_log(const char *format, ...);
#endif
