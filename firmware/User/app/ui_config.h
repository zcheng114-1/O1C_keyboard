#ifndef UI_CONFIG_H
#define UI_CONFIG_H

#include <stdint.h>

/* 主页 / CONFIG 菜单 / 亮度与上报率设置的状态机 */
void UI_Init(void);
void UI_Task(void);

/* 非主页面时返回 0，用于屏蔽编码器与按键的 HID 输出 */
uint8_t UI_MainActive(void);

#endif
