#include "bsp_clock.h"
#include "bsp_adc.h"
#include "ch32v30x_rcc.h"

static volatile uint32_t s_millis;

void bsp_clock_init(void)
{
    SystemCoreClockUpdate();
    RCC_USBCLK48MConfig(RCC_USBCLK48MCLKSource_USBPHY);
    RCC_USBHSPLLCLKConfig(RCC_HSBHSPLLCLKSource_HSE);
    RCC_USBHSConfig(RCC_USBPLL_Div2);
    RCC_USBHSPLLCKREFCLKConfig(RCC_USBHSPLLCKREFCLK_4M);
    RCC_USBHSPHYPLLALIVEcmd(ENABLE);
    RCC_AHBPeriphClockCmd(RCC_AHBPeriph_USBHS, ENABLE);
}

void bsp_systick_init(void)
{
    s_millis = 0U;

    SysTick->CTLR = 0U;
    SysTick->CMP = ((uint64_t)SystemCoreClock / 1000ULL) - 1ULL;
    SysTick->CNT = 0ULL;
    SysTick->SR = 0U;

    /* The STK interrupt also has to be enabled in the PFIC/NVIC, otherwise the
       core never dispatches SysTick even with CTLR.STIE set. Four-level nesting
       is active (startup INTR=0x0B), so bit[7:6] holds the preemption level;
       use level 3 (lowest) to keep ADC/USB above the 1 ms tick. */
    NVIC_ClearPendingIRQ(SysTick_IRQn);
    NVIC_SetPriority(SysTick_IRQn, (uint8_t)(3U << 6));
    NVIC_EnableIRQ(SysTick_IRQn);

    SysTick->CTLR = 0x0FU;
}

void SysTick_Handler(void) __attribute__((interrupt("WCH-Interrupt-fast")));
void SysTick_Handler(void)
{
    s_millis++;
    SysTick->SR = 0U;
}

uint32_t bsp_millis(void)
{
    return (uint32_t)(bsp_adc_get_block_count() / 8U);
}

void bsp_delay_ms(uint32_t ms)
{
    uint64_t ticks;

    if (ms == 0U) return;

    /* Use the WCH SysTick counter directly for short early-boot delays.
       This does not depend on SysTick_Handler running, which is important
       before all interrupt sources have been brought up. */
    ticks = ((uint64_t)SystemCoreClock * ms) / 1000ULL;
    SysTick->CTLR = 0U;
    SysTick->CNT = 0ULL;
    SysTick->CMP = ticks;
    SysTick->SR = 0U;
    SysTick->CTLR = 0x01U;
    while (SysTick->CNT < ticks) {
        __NOP();
    }
    SysTick->CTLR = 0U;
    /* Restore the 1 ms periodic time base used by bsp_millis(). */
    SysTick->CNT = 0ULL;
    SysTick->CMP = ((uint64_t)SystemCoreClock / 1000ULL) - 1ULL;
    SysTick->SR = 0U;
    SysTick->CTLR = 0x0FU;
}
