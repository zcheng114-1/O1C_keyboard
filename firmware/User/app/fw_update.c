#include "fw_update.h"

#include <string.h>

#include "board.h"
#include "bsp_clock.h"
#include "bsp_flash.h"
#include "bsp_iwdg.h"
#include "media_store.h"
#include "usbd_comp_kbd_comm.h"
#include "user_param_flash.h"

#define FW_UPLOAD_TIMEOUT_MS    8000U
#define FW_APPLY_DELAY_MS       180U

/*
 * 嵌入固件镜像的 20 B OTA 合法性标记（--gc-sections 通过 used + FwUpdate_Init 引用保留）。
 * 若要验证任意镜像，扫描 "O1C_OTA1" 后比对版本号、芯片代号、上限与前 16 B 的 IEEE CRC32。
 */
__attribute__((used, aligned(4)))
const O1cOtaMarker_t g_o1c_ota_marker = {
    { 'O', '1', 'C', '_', 'O', 'T', 'A', '1' },
    FW_OTA_MARKER_VERSION,
    FW_OTA_MARKER_CHIP_TAG,
    FW_OTA_MARKER_MAX_KB,
    0U,
    0xE5E8BC21UL,
};

static uint8_t fw_has_valid_ota_marker(const uint8_t *base, uint32_t len)
{
    uint32_t i;

    if (base == 0 || len < sizeof(O1cOtaMarker_t)) {
        return 0U;
    }
    for (i = 0U; i <= (len - sizeof(O1cOtaMarker_t)); i++) {
        const uint8_t *p = &base[i];
        /* 逐字节匹配，避免在 .rodata 中额外产生裸字符串 */
        if (p[0] == 'O' && p[1] == '1' && p[2] == 'C' && p[3] == '_' &&
            p[4] == 'O' && p[5] == 'T' && p[6] == 'A' && p[7] == '1') {
            uint16_t ota_ver  = (uint16_t)p[8]  | ((uint16_t)p[9]  << 8);
            uint16_t chip_tag = (uint16_t)p[10] | ((uint16_t)p[11] << 8);
            uint16_t max_kb   = (uint16_t)p[12] | ((uint16_t)p[13] << 8);
            uint32_t rx_crc   = (uint32_t)p[16] |
                                ((uint32_t)p[17] << 8) |
                                ((uint32_t)p[18] << 16) |
                                ((uint32_t)p[19] << 24);
            if (ota_ver >= 1U &&
                chip_tag == FW_OTA_MARKER_CHIP_TAG &&
                max_kb == FW_OTA_MARKER_MAX_KB &&
                UserParam_Crc32(p, 16U) == rx_crc) {
                return 1U;
            }
        }
    }
    return 0U;
}

/* CH32V307 寄存器常量（与 ch32v30x_flash.c / core_riscv.h 严格一致） */
#define FW_FLASH_KEY1           0x45670123UL
#define FW_FLASH_KEY2           0xCDEF89ABUL
#define FW_FLASH_CR_PER         0x00000002UL
#define FW_FLASH_CR_STRT        0x00000040UL
#define FW_FLASH_CR_LOCK        0x00000080UL
#define FW_FLASH_CR_FLOCK       0x00008000UL
#define FW_FLASH_CR_PAGE_PG     0x00010000UL
#define FW_FLASH_CR_PG_STRT     0x00200000UL
#define FW_FLASH_SR_BSY         0x00000001UL
#define FW_FLASH_SR_WR_BSY      0x00000002UL

#define FW_FLASH_BASE_REG       0x40022000UL
#define FW_IWDG_CTLR_REG        (*(volatile uint32_t *)0x40003000UL)
#define FW_PFIC_CFGR_REG        (*(volatile uint32_t *)0xE000E048UL)
#define FW_PFIC_KEY3            0xBEEF0000UL

static uint8_t  s_active;
static uint8_t  s_session;
static uint8_t  s_start_page;
static uint8_t  s_page_count;
static uint32_t s_total_bytes;
static uint32_t s_expected_crc;
static uint32_t s_rx_offset;
static uint32_t s_last_ms;
static uint8_t  s_prev_stream_en;

static uint8_t  s_apply_armed;
static uint32_t s_apply_arm_ms;
static uint32_t s_apply_src_addr;
static uint8_t  s_apply_pages;

static uint32_t fw_stage_page_addr(uint8_t page_idx)
{
    return BOARD_MEDIA_DATA_ADDRESS + ((uint32_t)page_idx * BOARD_MEDIA_PAGE_SIZE);
}

static void fw_end_session(void)
{
    if (s_active != 0U) {
        usbd_comp_set_sensor_stream_enabled(s_prev_stream_en);
    }
    s_active = 0U;
    s_session = 0U;
    s_start_page = 0U;
    s_page_count = 0U;
    s_total_bytes = 0U;
    s_expected_crc = 0U;
    s_rx_offset = 0U;
}

/*
 * 100% 驻留 SRAM (.data) 的极简搬运程序（naked 纯汇编，完全免疫 -msave-restore）：
 *   a0 = src_addr (暂存区起始 Flash 地址，4 KB 对齐)
 *   a1 = dst_addr (目标区起始 Flash 地址 0x08000000，4 KB 对齐)
 *   a2 = copy_pages (需写入的 4 KB 页数，1..16；其余应用页仅擦除)
 *   a3 = buf_addr (SRAM 内 256 B 中转缓冲，避免边写边读)
 *
 * 全程零 Flash 调用、零 libc、零 .rodata 依赖；完成回读校验后触发 PFIC 软复位。
 */
__attribute__((section(".data.fw_stub"), noinline, naked, noreturn))
static void fw_ram_copy_and_reset(uint32_t src_addr, uint32_t dst_addr,
                                  uint32_t copy_pages, uint32_t *buf_addr)
{
    (void)src_addr;
    (void)dst_addr;
    (void)copy_pages;
    (void)buf_addr;

    __asm volatile (
        /* 禁用全局中断（WCH U-mode 可访问 gintenr CSR 0x800） */
        "li      t0, 0x88\n"
        "csrc    0x800, t0\n"

        /* 寄存器基址与常量 */
        "li      s0, 0x40022000\n"      /* FLASH_R_BASE */
        "li      s1, 0x40003000\n"      /* IWDG->CTLR */
        "li      s2, 0xAAAA\n"          /* IWDG reload */
        "li      s3, 0\n"               /* p = 0 */

        /* 解锁标准与快速 Flash 模式 */
        "li      t0, 0x45670123\n"
        "li      t1, 0xCDEF89AB\n"
        "sw      t0, 0x04(s0)\n"        /* KEYR */
        "sw      t1, 0x04(s0)\n"
        "sw      t0, 0x24(s0)\n"        /* MODEKEYR */
        "sw      t1, 0x24(s0)\n"

        "1:\n"                          /* outer page loop: p = 0..15 */
        "li      s4, 0\n"               /* attempt = 0 */

        "2:\n"                          /* retry_page */
        "sw      s2, 0(s1)\n"           /* feed IWDG */
        "slli    t0, s3, 12\n"
        "add     s5, a1, t0\n"          /* s5 = page_dst */
        "add     s6, a0, t0\n"          /* s6 = page_src */

        /* 等待 SR_BSY == 0 */
        "3:\n"
        "lw      t0, 0x0C(s0)\n"
        "andi    t0, t0, 1\n"
        "bnez    t0, 3b\n"

        /* 标准 4 KB 页擦除: CTLR |= PER, ADDR = page_dst, CTLR |= STRT */
        "lw      t0, 0x10(s0)\n"
        "ori     t0, t0, 0x02\n"
        "sw      t0, 0x10(s0)\n"
        "sw      s5, 0x14(s0)\n"
        "lw      t0, 0x10(s0)\n"
        "ori     t0, t0, 0x40\n"
        "sw      t0, 0x10(s0)\n"

        "4:\n"
        "lw      t0, 0x0C(s0)\n"
        "andi    t0, t0, 1\n"
        "bnez    t0, 4b\n"

        "lw      t0, 0x10(s0)\n"
        "andi    t0, t0, -3\n"          /* ~0x02 */
        "sw      t0, 0x10(s0)\n"

        /* 超出 copy_pages 的应用页仅擦除即可 */
        "bgeu    s3, a2, 12f\n"

        /* 逐 256 B 块快速页编程: off = 0..3840 */
        "li      s7, 0\n"               /* off = 0 */

        "5:\n"                          /* chunk loop */
        "sw      s2, 0(s1)\n"           /* feed IWDG */

        /* 等待 SR_BSY == 0 */
        "6:\n"
        "lw      t0, 0x0C(s0)\n"
        "andi    t0, t0, 1\n"
        "bnez    t0, 6b\n"

        /* 先将 256 B (64 words) 从暂存 Flash 读入 SRAM 缓冲 a3 */
        "add     t1, s6, s7\n"          /* sp = page_src + off */
        "mv      t2, a3\n"              /* bp = buf */
        "li      t3, 64\n"
        "7:\n"
        "lw      t4, 0(t1)\n"
        "sw      t4, 0(t2)\n"
        "addi    t1, t1, 4\n"
        "addi    t2, t2, 4\n"
        "addi    t3, t3, -1\n"
        "bnez    t3, 7b\n"

        /* 启动快速页编程: CTLR |= CR_PAGE_PG (0x10000) */
        "li      t5, 0x10000\n"
        "lw      t0, 0x10(s0)\n"
        "or      t0, t0, t5\n"
        "sw      t0, 0x10(s0)\n"

        /* 等待 SR_BSY | SR_WR_BSY == 0 */
        "8:\n"
        "lw      t0, 0x0C(s0)\n"
        "andi    t0, t0, 3\n"
        "bnez    t0, 8b\n"

        /* 装载 64 个 word 到目标地址 */
        "mv      t1, a3\n"              /* bp = buf */
        "add     t2, s5, s7\n"          /* dp = page_dst + off */
        "li      t3, 64\n"
        "9:\n"
        "lw      t4, 0(t1)\n"
        "sw      t4, 0(t2)\n"
        "10:\n"
        "lw      t0, 0x0C(s0)\n"
        "andi    t0, t0, 2\n"           /* SR_WR_BSY */
        "bnez    t0, 10b\n"
        "addi    t1, t1, 4\n"
        "addi    t2, t2, 4\n"
        "addi    t3, t3, -1\n"
        "bnez    t3, 9b\n"

        /* 提交快速页编程: CTLR |= CR_PG_STRT (0x200000) */
        "li      t6, 0x200000\n"
        "lw      t0, 0x10(s0)\n"
        "or      t0, t0, t6\n"
        "sw      t0, 0x10(s0)\n"

        "11:\n"
        "lw      t0, 0x0C(s0)\n"
        "andi    t0, t0, 1\n"
        "bnez    t0, 11b\n"

        /* 清除 CR_PAGE_PG */
        "not     t5, t5\n"
        "lw      t0, 0x10(s0)\n"
        "and     t0, t0, t5\n"
        "sw      t0, 0x10(s0)\n"

        /* 逐字回读校验 */
        "mv      t1, a3\n"              /* bp = buf */
        "add     t2, s5, s7\n"          /* dp = page_dst + off */
        "li      t3, 64\n"
        "13:\n"
        "lw      t4, 0(t1)\n"
        "lw      t0, 0(t2)\n"
        "bne     t4, t0, 14f\n"
        "addi    t1, t1, 4\n"
        "addi    t2, t2, 4\n"
        "addi    t3, t3, -1\n"
        "bnez    t3, 13b\n"

        /* 下一 256 B 块 */
        "addi    s7, s7, 256\n"
        "li      t0, 4096\n"
        "bltu    s7, t0, 5b\n"
        "j       12f\n"

        "14:\n"                         /* 校验失败重试本页（最多一次） */
        "bnez    s4, 12f\n"
        "li      s4, 1\n"
        "j       2b\n"

        "12:\n"                         /* next page */
        "addi    s3, s3, 1\n"
        "li      t0, 16\n"
        "bltu    s3, t0, 1b\n"

        /* 锁定 Flash */
        "li      t0, 0x8080\n"          /* CR_FLOCK | CR_LOCK */
        "lw      t1, 0x10(s0)\n"
        "or      t1, t1, t0\n"
        "sw      t1, 0x10(s0)\n"

        /* 触发 PFIC 系统软复位 */
        "li      t0, 0xE000E048\n"
        "li      t1, 0xBEEF0080\n"
        "sw      t1, 0(t0)\n"

        "15:\n"
        "nop\n"
        "j       15b\n"
    );
}

static uint32_t s_fw_page_buf[64];

void FwUpdate_Init(void)
{
    /* 强制产生对 g_o1c_ota_marker 的真实重定位引用，防止 --gc-sections 回收 */
    __asm volatile ("" : : "r" (&g_o1c_ota_marker));
    s_active = 0U;
    s_apply_armed = 0U;
    fw_end_session();
}

uint8_t FwUpdate_IsUploading(void)
{
    return (s_active != 0U || s_apply_armed != 0U) ? 1U : 0U;
}

void FwUpdate_Task(void)
{
    if (s_apply_armed != 0U) {
        if ((uint32_t)(bsp_millis() - s_apply_arm_ms) >= FW_APPLY_DELAY_MS) {
            uint32_t src = s_apply_src_addr;
            uint32_t pages = s_apply_pages;
            s_apply_armed = 0U;
            fw_ram_copy_and_reset(src, FW_UPDATE_TARGET_BASE, pages, s_fw_page_buf);
        }
        return;
    }

    if (s_active != 0U) {
        if ((uint32_t)(bsp_millis() - s_last_ms) >= FW_UPLOAD_TIMEOUT_MS) {
            fw_end_session();
        }
    }
}

uint8_t FwUpdate_Begin(uint32_t fw_size, uint32_t fw_crc32, uint32_t target_base,
                       uint8_t session, uint8_t *out_start_page,
                       uint8_t *out_page_count)
{
    uint8_t need_pages;
    uint8_t start_page = 0U;
    uint8_t *buf;

    if (s_apply_armed != 0U || MediaStore_IsUploading() != 0U) {
        return MEDIA_ERR_BAD_STATE;
    }
    if (target_base != FW_UPDATE_TARGET_BASE && target_base != 0x00000000UL) {
        return MEDIA_ERR_BAD_ASSET;
    }
    if (fw_size < FW_UPDATE_MIN_BYTES || fw_size > FW_UPDATE_MAX_BYTES) {
        return MEDIA_ERR_BAD_LEN;
    }

    need_pages = (uint8_t)((fw_size + BOARD_MEDIA_PAGE_SIZE - 1U) / BOARD_MEDIA_PAGE_SIZE);
    if (need_pages == 0U || need_pages > FW_UPDATE_APP_TOTAL_PAGES) {
        return MEDIA_ERR_BAD_LEN;
    }

    if (MediaStore_FindHighFreeRange(need_pages, &start_page) == 0U) {
        return MEDIA_ERR_NO_SPACE;
    }

    buf = MediaStore_GetStageBuf();
    memset(buf, 0xFF, BOARD_MEDIA_PAGE_SIZE);

    if (s_active == 0U) {
        s_prev_stream_en = usbd_comp_get_sensor_stream_enabled();
    }
    usbd_comp_set_sensor_stream_enabled(0U);

    s_active = 1U;
    s_session = session;
    s_start_page = start_page;
    s_page_count = need_pages;
    s_total_bytes = fw_size;
    s_expected_crc = fw_crc32;
    s_rx_offset = 0U;
    s_last_ms = bsp_millis();

    if (out_start_page != 0) *out_start_page = start_page;
    if (out_page_count != 0) *out_page_count = need_pages;
    return MEDIA_OK;
}

uint8_t FwUpdate_WriteData(uint8_t session, uint32_t offset,
                           const uint8_t *data, uint16_t len,
                           uint32_t *out_next_offset, uint8_t *out_flushed)
{
    uint8_t *buf;
    uint8_t flushed = 0U;
    uint16_t pos = 0U;

    if (s_active == 0U || session != s_session) {
        return MEDIA_ERR_BAD_STATE;
    }
    if (data == 0 || len == 0U || offset != s_rx_offset ||
        len > (s_total_bytes - s_rx_offset)) {
        return MEDIA_ERR_BAD_OFFSET;
    }

    buf = MediaStore_GetStageBuf();
    s_last_ms = bsp_millis();

    while (pos < len) {
        uint32_t page_off = s_rx_offset % BOARD_MEDIA_PAGE_SIZE;
        uint32_t page_idx = s_rx_offset / BOARD_MEDIA_PAGE_SIZE;
        uint32_t space = BOARD_MEDIA_PAGE_SIZE - page_off;
        uint32_t chunk = (uint32_t)(len - pos);
        if (chunk > space) {
            chunk = space;
        }

        memcpy(&buf[page_off], &data[pos], chunk);
        pos = (uint16_t)(pos + chunk);
        s_rx_offset += chunk;

        if ((s_rx_offset % BOARD_MEDIA_PAGE_SIZE) == 0U) {
            uint32_t addr = fw_stage_page_addr((uint8_t)(s_start_page + page_idx));
            bsp_iwdg_feed();
            if (bsp_flash_write_page(addr, buf, BOARD_MEDIA_PAGE_SIZE) != 0U) {
                bsp_iwdg_feed();
                fw_end_session();
                return MEDIA_ERR_FLASH;
            }
            bsp_iwdg_feed();
            memset(buf, 0xFF, BOARD_MEDIA_PAGE_SIZE);
            flushed = 1U;
        }
    }

    if (out_next_offset != 0) *out_next_offset = s_rx_offset;
    if (out_flushed != 0) *out_flushed = flushed;
    return MEDIA_OK;
}

uint8_t FwUpdate_Commit(uint8_t session, uint32_t fw_size, uint32_t fw_crc32,
                        uint8_t *out_page_count)
{
    uint8_t *buf;
    uint32_t stage_base;
    uint32_t calc_crc;
    uint32_t word0;

    if (s_active == 0U || session != s_session) {
        return MEDIA_ERR_BAD_STATE;
    }
    if (fw_size != s_total_bytes || s_rx_offset != s_total_bytes || fw_crc32 != s_expected_crc) {
        fw_end_session();
        return MEDIA_ERR_BAD_OFFSET;
    }

    buf = MediaStore_GetStageBuf();

    /* 刷入最后不足 4 KB 的一页 */
    if ((s_rx_offset % BOARD_MEDIA_PAGE_SIZE) != 0U) {
        uint32_t last_page_idx = s_rx_offset / BOARD_MEDIA_PAGE_SIZE;
        uint32_t addr = fw_stage_page_addr((uint8_t)(s_start_page + last_page_idx));
        bsp_iwdg_feed();
        if (bsp_flash_write_page(addr, buf, BOARD_MEDIA_PAGE_SIZE) != 0U) {
            bsp_iwdg_feed();
            fw_end_session();
            return MEDIA_ERR_FLASH;
        }
        bsp_iwdg_feed();
    }

    stage_base = fw_stage_page_addr(s_start_page);

    /* 校验暂存区完整 IEEE CRC32 */
    bsp_iwdg_feed();
    calc_crc = UserParam_Crc32((const uint8_t *)stage_base, s_total_bytes);
    bsp_iwdg_feed();
    if (calc_crc != s_expected_crc) {
        fw_end_session();
        return MEDIA_ERR_BAD_ASSET;
    }

    /* 简单合法性检查：首字须为有效 RISC-V JAL 入口 (0x6F) */
    word0 = *(const uint32_t *)stage_base;
    if ((word0 & 0x7FU) != 0x6FU) {
        fw_end_session();
        return MEDIA_ERR_BAD_ASSET;
    }

    /* 校验 OTA 合法性标记（防止刷入不含 fw_update 或非 CH32V307 固件） */
    bsp_iwdg_feed();
    if (fw_has_valid_ota_marker((const uint8_t *)stage_base, s_total_bytes) == 0U) {
        fw_end_session();
        return MEDIA_ERR_BAD_ASSET;
    }
    bsp_iwdg_feed();

    /* 先武装延时搬运，让主循环把 ACK 发给上位机后再进 RAM stub */
    s_apply_src_addr = stage_base;
    s_apply_pages = s_page_count;
    s_apply_armed = 1U;
    s_apply_arm_ms = bsp_millis();

    if (out_page_count != 0) *out_page_count = s_page_count;
    s_active = 0U;
    return MEDIA_OK;
}

void FwUpdate_Abort(void)
{
    s_apply_armed = 0U;
    fw_end_session();
}
