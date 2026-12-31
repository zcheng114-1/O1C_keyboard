#ifndef BSP_IIC_H
#define BSP_IIC_H

#include <stdint.h>

/* 硬件 IIC：I2C2，PB10 = SCL，PB11 = SDA（复用开漏，依赖外部上拉），400 kbps */
void bsp_iic_init(void);

/* 重新配置 SCL 速率（用于 400 kHz 失败时降速重试） */
void bsp_iic_set_speed(uint32_t speed);

/* 同步完整传输：START + 地址(8 位含读写位) + 数据 + STOP，返回 0 表示成功（供初始化/探测使用） */
uint8_t bsp_iic_write(uint8_t addr, const uint8_t *buf, uint16_t len);

/* 非阻塞 DMA 传输（I2C2_TX = DMA1_Channel4，BTF 后发 STOP）：
   返回 0 已启动；1 正忙；2 参数无效；3 总线尚未空闲 */
uint8_t bsp_iic_write_async(uint8_t addr, const uint8_t *buf, uint16_t len);

/* 非阻塞状态与超时维护（主循环调用） */
void bsp_iic_poll(void);
uint8_t bsp_iic_is_busy(void);

/* 读取并清除上一次异步传输的错误码（0=成功，非 0=错误） */
uint8_t bsp_iic_take_error(void);

/* 等待异步传输结束并完成清理（供熄屏/亮屏等同步命令前调用） */
void bsp_iic_wait_idle(uint32_t timeout_ms);

#endif
