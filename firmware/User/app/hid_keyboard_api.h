#ifndef HID_KEYBOARD_API_H
#define HID_KEYBOARD_API_H

#include <stdint.h>

#define HID_KBD_BOOT_REPORT_SIZE  8U
#define HID_KBD_MAX_KEYS          6U
#define HID_KBD_PHYSICAL_KEYS     6U
#define HID_USAGE_KEYBOARD_ESC    0x29U

typedef enum {
    HID_PHYS_ADC_0 = 0,
    HID_PHYS_ADC_1 = 1,
    HID_PHYS_ADC_2 = 2,
    HID_PHYS_ADC_3 = 3,
    HID_PHYS_ENCODER = 4,
    HID_PHYS_ENC_KEY = 5
} HID_PhysSlot_t;

void HID_Kbd_Init(void);
void HID_Kbd_SetPhysicalKey(unsigned slot, uint8_t usage);
uint8_t HID_Kbd_GetPhysicalKey(unsigned slot);
void HID_Kbd_ClearPhysicalKey(unsigned slot);
void HID_Kbd_ClearAllPhysicalKeys(void);
void HID_Kbd_PackPhysicalReport(uint8_t report[HID_KBD_BOOT_REPORT_SIZE]);
void HID_Kbd_SyncLastReport(const uint8_t report[HID_KBD_BOOT_REPORT_SIZE]);
void HID_Kbd_ResetSync(void);
int8_t HID_Kbd_SendState(void);
void HID_Kbd_RequestSend(void);
#define HID_CONSUMER_VOL_UP       0x01U
#define HID_CONSUMER_VOL_DOWN     0x02U

void HID_Kbd_FlushIfDirty(void);
void HID_Consumer_SetBits(uint8_t bits);
uint8_t HID_Consumer_GetBits(void);
void HID_Consumer_SyncLastBits(uint8_t bits);
void HID_Consumer_ResetSync(void);
void HID_Consumer_FlushIfDirty(void);

#endif
