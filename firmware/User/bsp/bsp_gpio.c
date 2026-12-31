#include "bsp_gpio.h"
#include "board.h"
#include "ch32v30x_gpio.h"
#include "ch32v30x_rcc.h"

static void init_pins(GPIO_TypeDef *port, uint16_t pins, GPIOMode_TypeDef mode)
{
    GPIO_InitTypeDef cfg;
    cfg.GPIO_Pin = pins;
    cfg.GPIO_Speed = GPIO_Speed_50MHz;
    cfg.GPIO_Mode = mode;
    GPIO_Init(port, &cfg);
}

void bsp_gpio_init(void)
{
    RCC_APB2PeriphClockCmd(RCC_APB2Periph_AFIO |
                           RCC_APB2Periph_GPIOA |
                           RCC_APB2Periph_GPIOB |
                           RCC_APB2Periph_GPIOC, ENABLE);

    AFIO->PCFR1 = (AFIO->PCFR1 & ~AFIO_PCFR1_SWJ_CFG) |
                  AFIO_PCFR1_SWJ_CFG_JTAGDISABLE;

    init_pins(GPIOA, GPIO_Pin_0 | GPIO_Pin_1 | GPIO_Pin_2 | GPIO_Pin_3, GPIO_Mode_AIN);
    init_pins(GPIOB, BOARD_ENC_KEY_PIN, GPIO_Mode_IPU);
    init_pins(GPIOC, BOARD_STATUS_LED_PIN, GPIO_Mode_Out_PP);
    /* OLED 的 PB10/PB11 由 bsp_iic_init() 配置为 I2C2 复用开漏 */
    GPIO_SetBits(BOARD_STATUS_LED_PORT, BOARD_STATUS_LED_PIN);
}
