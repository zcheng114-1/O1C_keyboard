#include "bsp_adc.h"
#include "board.h"
#include "bsp_tim.h"
#include "ch32v30x_adc.h"
#include "ch32v30x_dma.h"
#include "ch32v30x_misc.h"
#include "ch32v30x_rcc.h"
#include "ch32v30x_tim.h"

static volatile uint16_t s_adc_dma[BOARD_ADC_DMA_HALFWORDS];
static volatile uint8_t s_latest_half;
static volatile uint32_t s_block_count;
extern void app_adc_block_isr(const uint16_t *block, uint8_t count);

static uint16_t apply_polarity(uint16_t raw)
{
    /* 霍尔传感器移至 PCB 背面后按压电压上升，直接保留正向 ADC 码值 */
    return (uint16_t)(raw & 0x0FFFU);
}

void bsp_adc_init(void)
{
    ADC_InitTypeDef adc;
    DMA_InitTypeDef dma;
    NVIC_InitTypeDef nvic;

    RCC_APB2PeriphClockCmd(RCC_APB2Periph_ADC1, ENABLE);
    RCC_ADCCLKConfig(RCC_PCLK2_Div6);

    DMA_DeInit(DMA1_Channel1);
    dma.DMA_PeripheralBaseAddr = (uint32_t)&ADC1->RDATAR;
    dma.DMA_MemoryBaseAddr = (uint32_t)s_adc_dma;
    dma.DMA_DIR = DMA_DIR_PeripheralSRC;
    dma.DMA_BufferSize = BOARD_ADC_DMA_HALFWORDS;
    dma.DMA_PeripheralInc = DMA_PeripheralInc_Disable;
    dma.DMA_MemoryInc = DMA_MemoryInc_Enable;
    dma.DMA_PeripheralDataSize = DMA_PeripheralDataSize_HalfWord;
    dma.DMA_MemoryDataSize = DMA_MemoryDataSize_HalfWord;
    dma.DMA_Mode = DMA_Mode_Circular;
    dma.DMA_Priority = DMA_Priority_VeryHigh;
    dma.DMA_M2M = DMA_M2M_Disable;
    DMA_Init(DMA1_Channel1, &dma);
    DMA_ITConfig(DMA1_Channel1, DMA_IT_HT | DMA_IT_TC | DMA_IT_TE, ENABLE);

    adc.ADC_Mode = ADC_Mode_Independent;
    adc.ADC_ScanConvMode = ENABLE;
    adc.ADC_ContinuousConvMode = DISABLE;
    adc.ADC_ExternalTrigConv = ADC_ExternalTrigConv_T2_CC2;
    adc.ADC_DataAlign = ADC_DataAlign_Right;
    adc.ADC_NbrOfChannel = BOARD_ADC_CHANNEL_COUNT;
    adc.ADC_OutputBuffer = ADC_OutputBuffer_Disable;
    adc.ADC_Pga = ADC_Pga_1;
    ADC_Init(ADC1, &adc);
    ADC_RegularChannelConfig(ADC1, ADC_Channel_0, 1U, ADC_SampleTime_13Cycles5);
    ADC_RegularChannelConfig(ADC1, ADC_Channel_1, 2U, ADC_SampleTime_13Cycles5);
    ADC_RegularChannelConfig(ADC1, ADC_Channel_2, 3U, ADC_SampleTime_13Cycles5);
    ADC_RegularChannelConfig(ADC1, ADC_Channel_3, 4U, ADC_SampleTime_13Cycles5);
    ADC_ExternalTrigConvCmd(ADC1, ENABLE);
    ADC_DMACmd(ADC1, ENABLE);
    ADC_Cmd(ADC1, ENABLE);
    ADC_ResetCalibration(ADC1);
    while (ADC_GetResetCalibrationStatus(ADC1) != RESET) {}
    ADC_StartCalibration(ADC1);
    while (ADC_GetCalibrationStatus(ADC1) != RESET) {}

    nvic.NVIC_IRQChannel = DMA1_Channel1_IRQn;
    nvic.NVIC_IRQChannelPreemptionPriority = 0U;
    nvic.NVIC_IRQChannelSubPriority = 0U;
    nvic.NVIC_IRQChannelCmd = ENABLE;
    NVIC_Init(&nvic);
}

void bsp_adc_start(void)
{
    DMA_Cmd(DMA1_Channel1, ENABLE);
    bsp_tim2_start();
}

uint16_t bsp_adc_get_raw(uint8_t channel)
{
    if (channel >= BOARD_ADC_CHANNEL_COUNT) {
        return 0U;
    }
    return apply_polarity(s_adc_dma[(uint16_t)s_latest_half *
                                    (BOARD_ADC_DMA_HALFWORDS / 2U) +
                                    (BOARD_ADC_DMA_HALFWORDS / 2U) -
                                    BOARD_ADC_CHANNEL_COUNT + channel]);
}

void bsp_adc_get_raw_codes(uint16_t *values, uint8_t count)
{
    uint8_t half;
    uint8_t i;
    uint16_t base;

    if (values == 0 || count == 0U) return;
    if (count > BOARD_ADC_CHANNEL_COUNT) count = BOARD_ADC_CHANNEL_COUNT;

    /* Copy one completed DMA half as a coherent four channel snapshot. */
    __disable_irq();
    half = s_latest_half;
    base = (uint16_t)(half * (BOARD_ADC_DMA_HALFWORDS / 2U) +
                      (BOARD_ADC_DMA_HALFWORDS / 2U) - BOARD_ADC_CHANNEL_COUNT);
    for (i = 0U; i < count; ++i) {
        values[i] = (uint16_t)(s_adc_dma[base + i] & 0x0FFFU);
    }
    __enable_irq();
}

uint16_t bsp_adc_get_oversampled(uint8_t channel, uint8_t samples)
{
    uint32_t sum = 0U;
    uint8_t i;
    uint16_t latest_index;
    if (channel >= BOARD_ADC_CHANNEL_COUNT || samples == 0U) {
        return 0U;
    }
    if (samples > BOARD_ADC_TRIGGERS_PER_BLOCK) {
        samples = BOARD_ADC_TRIGGERS_PER_BLOCK;
    }
    latest_index = (uint16_t)(s_latest_half * (BOARD_ADC_DMA_HALFWORDS / 2U) +
                              (BOARD_ADC_DMA_HALFWORDS / 2U) - BOARD_ADC_CHANNEL_COUNT + channel);
    for (i = 0U; i < samples; ++i) {
        uint16_t index = (uint16_t)(latest_index - (uint16_t)i * BOARD_ADC_CHANNEL_COUNT);
        sum += apply_polarity(s_adc_dma[index]);
    }
    return (uint16_t)(sum / samples);
}

uint32_t bsp_adc_get_block_count(void)
{
    return s_block_count;
}

void bsp_adc_debug_dump(const char *tag)
{
    (void)tag;
}

void DMA1_Channel1_IRQHandler(void) __attribute__((interrupt("WCH-Interrupt-fast")));
void DMA1_Channel1_IRQHandler(void)
{
    if (DMA_GetITStatus(DMA1_IT_HT1) != RESET) {
        DMA_ClearITPendingBit(DMA1_IT_HT1);
        s_block_count++;
        s_latest_half = 0U;
        app_adc_block_isr((const uint16_t *)&s_adc_dma[0], BOARD_ADC_DMA_HALFWORDS / 2U);
    }
    if (DMA_GetITStatus(DMA1_IT_TC1) != RESET) {
        DMA_ClearITPendingBit(DMA1_IT_TC1);
        s_block_count++;
        s_latest_half = 1U;
        app_adc_block_isr((const uint16_t *)&s_adc_dma[BOARD_ADC_DMA_HALFWORDS / 2U],
                          BOARD_ADC_DMA_HALFWORDS / 2U);
    }
    if (DMA_GetITStatus(DMA1_IT_TE1) != RESET) {
        DMA_ClearITPendingBit(DMA1_IT_TE1);
    }
}
