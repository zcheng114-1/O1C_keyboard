#ifndef BSP_FLASH_H
#define BSP_FLASH_H

#include <stdint.h>

/* CH32V307 标准模式下一页 = 4 KB */
#define BSP_FLASH_PAGE_SIZE 4096U

/**
 * @brief  擦除整页并写入数据（地址需 4 字节对齐）
 * @return 0 成功，非 0 失败
 */
uint8_t bsp_flash_write_page(uint32_t address, const void *data, uint32_t len);

#endif
