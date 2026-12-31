#ifndef BOARD_H
#define BOARD_H

#include "ch32v30x.h"

#define BOARD_SYSCLK_HZ             144000000UL
#define BOARD_PCLK1_HZ               72000000UL
#define BOARD_PCLK2_HZ               72000000UL
#define BOARD_ADC_CLK_HZ             12000000UL
#define BOARD_PARAM_PAGE_ADDRESS   0x0803F000UL
#define BOARD_MEDIA_DIR_A_ADDRESS  0x08010000UL
#define BOARD_MEDIA_DIR_B_ADDRESS  0x08011000UL
#define BOARD_MEDIA_DATA_ADDRESS   0x08012000UL
#define BOARD_MEDIA_PAGE_SIZE      4096U
#define BOARD_MEDIA_PAGE_COUNT     45U

#define BOARD_ADC_CHANNEL_COUNT             4U
#define BOARD_ADC_TRIGGERS_PER_BLOCK        4U
#define BOARD_ADC_DMA_HALFWORDS            32U

#define BOARD_ENC_KEY_PORT            GPIOB
#define BOARD_ENC_KEY_PIN             GPIO_Pin_4
#define BOARD_ENC_A_PORT              GPIOC
#define BOARD_ENC_A_PIN               GPIO_Pin_6
#define BOARD_ENC_B_PORT              GPIOC
#define BOARD_ENC_B_PIN               GPIO_Pin_7
#define BOARD_STATUS_LED_PORT         GPIOC
#define BOARD_STATUS_LED_PIN          GPIO_Pin_10

#define BOARD_OLED_IIC                I2C2
#define BOARD_OLED_IIC_PORT           GPIOB
#define BOARD_OLED_IIC_SCL_PIN        GPIO_Pin_10
#define BOARD_OLED_IIC_SDA_PIN        GPIO_Pin_11
#define BOARD_OLED_IIC_ADDR           0x78U
#define BOARD_OLED_IIC_SPEED          400000U
#define BOARD_OLED_RES_PORT           GPIOB
#define BOARD_OLED_RES_PIN            GPIO_Pin_12

#define BOARD_USB_DM_PORT             GPIOB
#define BOARD_USB_DM_PIN              GPIO_Pin_6
#define BOARD_USB_DP_PORT             GPIOB
#define BOARD_USB_DP_PIN              GPIO_Pin_7

#define BOARD_WS2812_PORT             GPIOB
#define BOARD_WS2812_PIN              GPIO_Pin_15
#define BOARD_WS2812_LED_COUNT        4U

#endif
