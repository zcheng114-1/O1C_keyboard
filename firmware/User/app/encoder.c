#include "encoder.h"
#include "board.h"
#include "hid_keyboard_api.h"
#include "ch32v30x_gpio.h"
#include "ch32v30x_tim.h"

#define HID_KEY_DOWN 0x51U
#define HID_KEY_UP   0x52U

encoder_t g_encoder;

static volatile uint8_t s_hid_enabled = 1U;
static volatile uint8_t s_enc_key_usage = HID_USAGE_KEYBOARD_ESC;
static volatile uint8_t s_enc_cw_action = ENCODER_ACT_DOWN;
static volatile uint8_t s_enc_ccw_action = ENCODER_ACT_UP;

void Encoder_SetHidOutput(uint8_t enabled)
{
    s_hid_enabled = (enabled != 0U) ? 1U : 0U;
}

void Encoder_SetKeyUsage(uint8_t usage)
{
    s_enc_key_usage = usage;
}

uint8_t Encoder_GetKeyUsage(void)
{
    return s_enc_key_usage;
}

void Encoder_SetCwAction(uint8_t action)
{
    if (action < ENCODER_ACT_COUNT) {
        s_enc_cw_action = action;
    }
}

uint8_t Encoder_GetCwAction(void)
{
    return s_enc_cw_action;
}

void Encoder_SetCcwAction(uint8_t action)
{
    if (action < ENCODER_ACT_COUNT) {
        s_enc_ccw_action = action;
    }
}

uint8_t Encoder_GetCcwAction(void)
{
    return s_enc_ccw_action;
}

static void encoder_push(encoder_t *encoder, uint8_t action)
{
    if ((s_hid_enabled == 0U) || (encoder->q_count >= ENCODER_PULSE_QUEUE)) {
        return;
    }
    encoder->queue[encoder->q_head] = action;
    encoder->q_head = (uint8_t)((encoder->q_head + 1U) % ENCODER_PULSE_QUEUE);
    encoder->q_count++;
}

static void encoder_release_action(uint8_t action)
{
    if ((action == ENCODER_ACT_VOL_UP) || (action == ENCODER_ACT_VOL_DOWN)) {
        HID_Consumer_SetBits(0U);
    } else {
        HID_Kbd_ClearPhysicalKey(HID_PHYS_ENCODER);
        HID_Kbd_RequestSend();
    }
}

static void encoder_press_action(uint8_t action)
{
    switch (action) {
    case ENCODER_ACT_UP:
        HID_Kbd_SetPhysicalKey(HID_PHYS_ENCODER, HID_KEY_UP);
        HID_Kbd_RequestSend();
        break;
    case ENCODER_ACT_DOWN:
        HID_Kbd_SetPhysicalKey(HID_PHYS_ENCODER, HID_KEY_DOWN);
        HID_Kbd_RequestSend();
        break;
    case ENCODER_ACT_VOL_UP:
        HID_Consumer_SetBits(HID_CONSUMER_VOL_UP);
        break;
    case ENCODER_ACT_VOL_DOWN:
        HID_Consumer_SetBits(HID_CONSUMER_VOL_DOWN);
        break;
    default:
        break;
    }
}

static void encoder_pulse_task(encoder_t *encoder)
{
    if (s_hid_enabled == 0U) {
        if (encoder->active != 0U) {
            encoder_release_action(encoder->active_action);
            encoder->active = 0U;
        }
        HID_Kbd_ClearPhysicalKey(HID_PHYS_ENCODER);
        HID_Consumer_SetBits(0U);
        encoder->q_count = 0U;
        encoder->gap_ticks = 0U;
        return;
    }

    if (encoder->active != 0U) {
        if (encoder->hold_ticks > 0U) {
            encoder->hold_ticks--;
        }
        if (encoder->hold_ticks == 0U) {
            encoder_release_action(encoder->active_action);
            encoder->active = 0U;
            encoder->gap_ticks = ENCODER_PULSE_GAP_BLOCKS;
        }
        return;
    }

    if (encoder->gap_ticks > 0U) {
        encoder->gap_ticks--;
        return;
    }

    if (encoder->q_count != 0U) {
        uint8_t action = encoder->queue[encoder->q_tail];
        encoder->q_tail = (uint8_t)((encoder->q_tail + 1U) % ENCODER_PULSE_QUEUE);
        encoder->q_count--;
        encoder_press_action(action);
        encoder->active = 1U;
        encoder->active_action = action;
        encoder->hold_ticks = ENCODER_PULSE_BLOCKS;
    }
}

void Encoder_Init(encoder_t *encoder, TIM_TypeDef *tim)
{
    if (encoder == 0) {
        return;
    }
    encoder->tim = tim;
    encoder->last_cnt = (tim != 0) ? (uint16_t)TIM_GetCounter(tim) : 0U;
    encoder->remainder = 0;
    encoder->net_steps = 0;
    encoder->forward_steps = 0U;
    encoder->reverse_steps = 0U;
    encoder->last_step_dir = ENCODER_DIR_NONE;
    encoder->q_head = 0U;
    encoder->q_tail = 0U;
    encoder->q_count = 0U;
    encoder->active = 0U;
    encoder->active_action = ENCODER_ACT_UP;
    encoder->hold_ticks = 0U;
    encoder->gap_ticks = 0U;
    encoder->suppress = 0U;
    HID_Kbd_ClearPhysicalKey(HID_PHYS_ENCODER);
    HID_Consumer_SetBits(0U);
}

void Encoder_Process(encoder_t *encoder)
{
    uint16_t cnt;
    int16_t delta;
    int32_t threshold = (int32_t)ENCODER_COUNTS_PER_STEP;

    if ((encoder == 0) || (encoder->tim == 0)) {
        return;
    }

    cnt = (uint16_t)TIM_GetCounter(encoder->tim);

    if (GPIO_ReadInputDataBit(BOARD_ENC_KEY_PORT, BOARD_ENC_KEY_PIN) == Bit_RESET) {
        encoder->suppress = ENCODER_KEY_HOLDOFF_BLOCKS;
    }

    if (encoder->suppress != 0U) {
        encoder->suppress--;
        encoder->last_cnt = cnt;
        encoder->remainder = 0;
        encoder_pulse_task(encoder);
        return;
    }

    /* 适配新版 15P/30D EC11 硬件相位：反转底层计数方向，同步对齐菜单、方向键与上位机旋钮 */
    delta = (int16_t)(encoder->last_cnt - cnt);
    encoder->last_cnt = cnt;
    encoder->remainder += (int32_t)delta;

    /* FORWARD (net_steps++) = 逆时针 CCW；REVERSE (net_steps--) = 顺时针 CW */
    while (encoder->remainder >= threshold) {
        encoder->remainder -= threshold;
        encoder->forward_steps++;
        encoder->net_steps++;
        encoder->last_step_dir = ENCODER_DIR_FORWARD;
        encoder_push(encoder, s_enc_ccw_action);
    }

    while (encoder->remainder <= -threshold) {
        encoder->remainder += threshold;
        encoder->reverse_steps++;
        encoder->net_steps--;
        encoder->last_step_dir = ENCODER_DIR_REVERSE;
        encoder_push(encoder, s_enc_cw_action);
    }

    encoder_pulse_task(encoder);
}

int32_t Encoder_GetNetSteps(const encoder_t *encoder)
{
    return (encoder != 0) ? encoder->net_steps : 0;
}

uint32_t Encoder_GetForwardSteps(const encoder_t *encoder)
{
    return (encoder != 0) ? encoder->forward_steps : 0U;
}

uint32_t Encoder_GetReverseSteps(const encoder_t *encoder)
{
    return (encoder != 0) ? encoder->reverse_steps : 0U;
}

encoder_dir_t Encoder_GetLastStepDir(const encoder_t *encoder)
{
    return (encoder != 0) ? encoder->last_step_dir : ENCODER_DIR_NONE;
}
