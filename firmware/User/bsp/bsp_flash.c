#include "bsp_flash.h"

#include "ch32v30x_flash.h"

#include <string.h>

#define BSP_FLASH_FAST_PAGE_BYTES 256U
#define BSP_FLASH_FAST_PAGE_WORDS 64U

static uint32_t flash_irq_save(void)
{
    uint32_t gintenr;
    __asm volatile ("csrr %0, 0x800" : "=r" (gintenr));
    __disable_irq();
    return gintenr;
}

static void flash_irq_restore(uint32_t gintenr)
{
    __asm volatile ("csrs 0x800, %0" : : "r" (gintenr & 0x88U));
}

uint8_t bsp_flash_write_page(uint32_t address, const void *data, uint32_t len)
{
    const uint8_t *src = (const uint8_t *)data;
    uint32_t offset;
    uint32_t chunk_buf[BSP_FLASH_FAST_PAGE_WORDS];
    uint8_t failed = 0U;

    if ((data == 0) || (len == 0U) || (len > 4096U) || ((address & 0xFFFU) != 0U)) {
        return 1U;
    }

    /* 先用 4 KB 标准擦除，再用 256 B 快速页编程写满覆盖 len 的所有块
       （CH32V307 擦除后读出为 0xE339E339，因此不能跳过全 0xFF 块） */
    FLASH_Unlock();
    if (FLASH_ErasePage(address) != FLASH_COMPLETE) {
        FLASH_Lock();
        return 1U;
    }

    FLASH_Unlock_Fast();
    for (offset = 0U; offset < len; offset += BSP_FLASH_FAST_PAGE_BYTES) {
        uint32_t remain = len - offset;
        uint32_t copy_len = (remain >= BSP_FLASH_FAST_PAGE_BYTES)
                                ? BSP_FLASH_FAST_PAGE_BYTES
                                : remain;
        uint32_t irq;

        memset(chunk_buf, 0xFF, sizeof(chunk_buf));
        memcpy(chunk_buf, &src[offset], copy_len);

        irq = flash_irq_save();
        FLASH_ProgramPage_Fast(address + offset, chunk_buf);
        flash_irq_restore(irq);

        if (memcmp((const void *)(address + offset), chunk_buf, BSP_FLASH_FAST_PAGE_BYTES) != 0) {
            failed = 1U;
            break;
        }
    }
    FLASH_Lock_Fast();
    FLASH_Lock();
    return failed;
}
