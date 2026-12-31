#ifndef ENCODER_H
#define ENCODER_H

#include <stdint.h>
#include "ch32v30x.h"

typedef enum {
    ENCODER_DIR_NONE = 0,
    ENCODER_DIR_FORWARD,
    ENCODER_DIR_REVERSE
} encoder_dir_t;

/* EC11 机械编码器：15 脉冲 / 30 定位（12°/档），TIM3 四倍频解码 → 60 计数/圈 → 2 计数记 1 步 */
#define ENCODER_STEPS_PER_REV      30U
#define ENCODER_COUNTS_PER_STEP    2
#define ENCODER_TASK_HZ            8000U
#define ENCODER_PULSE_MS           15U
#define ENCODER_PULSE_GAP_MS       10U
#define ENCODER_PULSE_BLOCKS       ((uint16_t)((ENCODER_PULSE_MS * ENCODER_TASK_HZ) / 1000U))
#define ENCODER_PULSE_GAP_BLOCKS   ((uint16_t)((ENCODER_PULSE_GAP_MS * ENCODER_TASK_HZ) / 1000U))
#define ENCODER_PULSE_QUEUE        8U
#define ENCODER_KEY_HOLDOFF_BLOCKS 200U

/* EC11 旋钮单向动作编码（CW / CCW 可独立配置） */
#define ENCODER_ACT_UP             0U  /* 键盘 ↑ (HID 0x52) */
#define ENCODER_ACT_DOWN           1U  /* 键盘 ↓ (HID 0x51) */
#define ENCODER_ACT_VOL_UP         2U  /* Consumer 音量+ (0xE9) */
#define ENCODER_ACT_VOL_DOWN       3U  /* Consumer 音量- (0xEA) */
#define ENCODER_ACT_COUNT          4U

typedef struct {
    TIM_TypeDef *tim;
    uint16_t last_cnt;
    int32_t remainder;
    volatile int32_t net_steps;
    uint32_t forward_steps;
    uint32_t reverse_steps;
    encoder_dir_t last_step_dir;
    uint8_t queue[ENCODER_PULSE_QUEUE];
    uint8_t q_head;
    uint8_t q_tail;
    uint8_t q_count;
    uint8_t active;
    uint8_t active_action;
    uint16_t hold_ticks;
    uint16_t gap_ticks;
    uint16_t suppress;
} encoder_t;

extern encoder_t g_encoder;

void Encoder_Init(encoder_t *encoder, TIM_TypeDef *tim);
void Encoder_Process(encoder_t *encoder);

/* 配置菜单等非主页面场景下关闭编码器/按键的 HID 输出 */
void Encoder_SetHidOutput(uint8_t enabled);

/* 编码器按键 HID Usage（默认 0x29 = ESC）与旋钮顺/逆时针动作配置 */
void Encoder_SetKeyUsage(uint8_t usage);
uint8_t Encoder_GetKeyUsage(void);
void Encoder_SetCwAction(uint8_t action);
uint8_t Encoder_GetCwAction(void);
void Encoder_SetCcwAction(uint8_t action);
uint8_t Encoder_GetCcwAction(void);

int32_t Encoder_GetNetSteps(const encoder_t *encoder);
uint32_t Encoder_GetForwardSteps(const encoder_t *encoder);
uint32_t Encoder_GetReverseSteps(const encoder_t *encoder);
encoder_dir_t Encoder_GetLastStepDir(const encoder_t *encoder);

#endif
