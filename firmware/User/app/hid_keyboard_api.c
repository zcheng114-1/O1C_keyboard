#include "hid_keyboard_api.h"
#include "usbd_comp_kbd_comm.h"
#include "ch32v30x.h"

#include <string.h>

static uint8_t s_phys[HID_KBD_PHYSICAL_KEYS];
static volatile uint8_t s_kbd_dirty;
static uint8_t s_last_report[HID_KBD_BOOT_REPORT_SIZE];
static uint8_t s_last_valid;
static volatile uint8_t s_cons_bits;
static volatile uint8_t s_cons_dirty;
static uint8_t s_cons_last;
static uint8_t s_cons_last_valid;

void HID_Kbd_Init(void)
{
    (void)memset(s_phys, 0, sizeof(s_phys));
    s_kbd_dirty = 0U;
    s_last_valid = 0U;
    s_cons_bits = 0U;
    s_cons_dirty = 0U;
    s_cons_last = 0U;
    s_cons_last_valid = 0U;
}

void HID_Kbd_SetPhysicalKey(unsigned slot, uint8_t usage)
{
    if (slot < HID_KBD_PHYSICAL_KEYS) {
        s_phys[slot] = usage;
    }
}

uint8_t HID_Kbd_GetPhysicalKey(unsigned slot)
{
    return (slot < HID_KBD_PHYSICAL_KEYS) ? s_phys[slot] : 0U;
}

void HID_Kbd_ClearPhysicalKey(unsigned slot)
{
    HID_Kbd_SetPhysicalKey(slot, 0U);
}

void HID_Kbd_ClearAllPhysicalKeys(void)
{
    (void)memset(s_phys, 0, sizeof(s_phys));
}

void HID_Kbd_PackPhysicalReport(uint8_t report[HID_KBD_BOOT_REPORT_SIZE])
{
    unsigned i;

    (void)memset(report, 0, HID_KBD_BOOT_REPORT_SIZE);
    for (i = 0U; i < HID_KBD_MAX_KEYS; i++) {
        report[2U + i] = s_phys[i];
    }
}

void HID_Kbd_SyncLastReport(const uint8_t report[HID_KBD_BOOT_REPORT_SIZE])
{
    memcpy(s_last_report, report, HID_KBD_BOOT_REPORT_SIZE);
    s_last_valid = 1U;
    s_kbd_dirty = 0U;
}

void HID_Kbd_ResetSync(void)
{
    s_last_valid = 0U;
    s_kbd_dirty = 1U;
}

int8_t HID_Kbd_SendState(void)
{
    uint8_t report[HID_KBD_BOOT_REPORT_SIZE];
    int8_t r;

    HID_Kbd_PackPhysicalReport(report);
    if ((s_last_valid != 0U) &&
        (memcmp(report, s_last_report, HID_KBD_BOOT_REPORT_SIZE) == 0)) {
        return 0;
    }
    r = (int8_t)usbd_comp_send_kbd_report(report);
    if (r == 0) {
        memcpy(s_last_report, report, HID_KBD_BOOT_REPORT_SIZE);
        s_last_valid = 1U;
    }
    return r;
}

void HID_Kbd_RequestSend(void)
{
    s_kbd_dirty = 1U;
}

void HID_Kbd_FlushIfDirty(void)
{
    uint32_t gintenr;

    if (s_kbd_dirty == 0U) {
        return;
    }

    /* ADC DMA 中断（抢占优先级 0）高于 USBHS 中断（1），可能在打包过程中
       改写 s_phys[]；若它恰好落在打包完成与清 dirty 之间，这次状态变化会被
       清掉。因此“读 dirty → 打包 → 入队 → 清 dirty”整段关中断执行。 */
    __asm volatile ("csrr %0, 0x800" : "=r" (gintenr));
    __disable_irq();
    if (s_kbd_dirty != 0U) {
        /* Keep the request pending when the USB report queue is full.  The
           old code cleared it before enqueueing, so a transient full queue
           permanently dropped a key transition. */
        if (HID_Kbd_SendState() == 0) {
            s_kbd_dirty = 0U;
        }
    }
    __asm volatile ("csrs 0x800, %0" : : "r" (gintenr & 0x88U));
}

void HID_Consumer_SetBits(uint8_t bits)
{
    s_cons_bits = bits;
    s_cons_dirty = 1U;
}

uint8_t HID_Consumer_GetBits(void)
{
    return s_cons_bits;
}

void HID_Consumer_SyncLastBits(uint8_t bits)
{
    s_cons_last = bits;
    s_cons_last_valid = 1U;
    s_cons_dirty = 0U;
}

void HID_Consumer_ResetSync(void)
{
    s_cons_last_valid = 0U;
    s_cons_dirty = 1U;
}

void HID_Consumer_FlushIfDirty(void)
{
    uint32_t gintenr;

    if (s_cons_dirty == 0U) {
        return;
    }

    __asm volatile ("csrr %0, 0x800" : "=r" (gintenr));
    __disable_irq();
    if (s_cons_dirty != 0U) {
        uint8_t bits = s_cons_bits;
        if ((s_cons_last_valid == 0U) || (bits != s_cons_last)) {
            if (usbd_comp_send_consumer_report(bits) == 0U) {
                s_cons_last = bits;
                s_cons_last_valid = 1U;
                s_cons_dirty = 0U;
            }
        } else {
            s_cons_dirty = 0U;
        }
    }
    __asm volatile ("csrs 0x800, %0" : : "r" (gintenr & 0x88U));
}
