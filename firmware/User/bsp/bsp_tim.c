#include "bsp_tim.h"
#include "board.h"
#include "ch32v30x_gpio.h"
#include "ch32v30x_rcc.h"
#include "ch32v30x_tim.h"

void bsp_tim2_init(void)
{
    TIM_TimeBaseInitTypeDef base;
    TIM_OCInitTypeDef oc;

    RCC_APB1PeriphClockCmd(RCC_APB1Periph_TIM2, ENABLE);
    TIM_DeInit(TIM2);

    base.TIM_Prescaler = 44U;
    base.TIM_CounterMode = TIM_CounterMode_Up;
    base.TIM_Period = 99U;
    base.TIM_ClockDivision = TIM_CKD_DIV1;
    base.TIM_RepetitionCounter = 0U;
    TIM_TimeBaseInit(TIM2, &base);

    TIM_OCStructInit(&oc);
    oc.TIM_OCMode = TIM_OCMode_PWM1;
    oc.TIM_OutputState = TIM_OutputState_Enable;
    oc.TIM_Pulse = 50U;
    oc.TIM_OCPolarity = TIM_OCPolarity_High;
    TIM_OC2Init(TIM2, &oc);
    TIM_OC2PreloadConfig(TIM2, TIM_OCPreload_Disable);
    TIM_SelectOutputTrigger(TIM2, TIM_TRGOSource_OC2Ref);
    TIM_Cmd(TIM2, DISABLE);
}

void bsp_tim2_start(void)
{
    TIM_Cmd(TIM2, ENABLE);
}

void bsp_tim3_encoder_init(void)
{
    GPIO_InitTypeDef gpio;
    TIM_TimeBaseInitTypeDef base;

    RCC_APB2PeriphClockCmd(RCC_APB2Periph_AFIO | RCC_APB2Periph_GPIOC, ENABLE);
    RCC_APB1PeriphClockCmd(RCC_APB1Periph_TIM3, ENABLE);

    GPIO_PinRemapConfig(GPIO_FullRemap_TIM3, ENABLE);

    gpio.GPIO_Pin = BOARD_ENC_A_PIN | BOARD_ENC_B_PIN;
    gpio.GPIO_Speed = GPIO_Speed_50MHz;
    gpio.GPIO_Mode = GPIO_Mode_IPU;
    GPIO_Init(BOARD_ENC_A_PORT, &gpio);

    TIM_DeInit(TIM3);
    base.TIM_Prescaler = 0U;
    base.TIM_CounterMode = TIM_CounterMode_Up;
    base.TIM_Period = 0xFFFFU;
    base.TIM_ClockDivision = TIM_CKD_DIV1;
    base.TIM_RepetitionCounter = 0U;
    TIM_TimeBaseInit(TIM3, &base);

    TIM_EncoderInterfaceConfig(TIM3, TIM_EncoderMode_TI12,
                               TIM_ICPolarity_Rising, TIM_ICPolarity_Rising);
    TIM_SetCounter(TIM3, 0U);
    TIM_Cmd(TIM3, ENABLE);
}
