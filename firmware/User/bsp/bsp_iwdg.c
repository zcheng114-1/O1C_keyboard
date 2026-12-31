#include "bsp_iwdg.h"
#include "ch32v30x_iwdg.h"
void bsp_iwdg_init(void)
{
    IWDG_WriteAccessCmd(IWDG_WriteAccess_Enable);
    IWDG_SetPrescaler(IWDG_Prescaler_64);
    IWDG_SetReload(0x0FFFU);
    IWDG_ReloadCounter();
    IWDG_Enable();
}
void bsp_iwdg_feed(void)
{
    IWDG_ReloadCounter();
}
