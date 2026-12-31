#include "bsp_iic.h"
#include "board.h"
#include "bsp_clock.h"
#include "ch32v30x_dma.h"
#include "ch32v30x_gpio.h"
#include "ch32v30x_i2c.h"
#include "ch32v30x_misc.h"
#include "ch32v30x_rcc.h"

/* 单个事件的最长忙等次数，防止从机异常时卡死在同步轮询里 */
#define BSP_IIC_TIMEOUT_LOOPS    200000U
/* 异步单次传输超时（ms），覆盖 100 kHz 下 129 B ≈ 12 ms 并留足余量 */
#define BSP_IIC_ASYNC_TIMEOUT_MS 50U

typedef enum {
    IIC_ASYNC_IDLE = 0,
    IIC_ASYNC_WAIT_SB,
    IIC_ASYNC_WAIT_ADDR,
    IIC_ASYNC_WAIT_DMA,
    IIC_ASYNC_WAIT_BTF
} iic_async_state_t;

static volatile iic_async_state_t s_async_state = IIC_ASYNC_IDLE;
static volatile uint8_t s_async_addr;
static volatile uint8_t s_async_err;
static uint32_t s_async_start_ms;

/* 等待指定 I2C 事件：0 成功，1 超时，2 收到 NACK */
static uint8_t iic_wait_event(uint32_t event)
{
    uint32_t timeout = BSP_IIC_TIMEOUT_LOOPS;

    while (I2C_CheckEvent(BOARD_OLED_IIC, event) != READY) {
        if (I2C_GetFlagStatus(BOARD_OLED_IIC, I2C_FLAG_AF) != RESET) {
            return 2U;
        }
        if (--timeout == 0U) {
            return 1U;
        }
    }

    return 0U;
}

/* 等待总线空闲，返回 0 表示空闲 */
static uint8_t iic_wait_idle(void)
{
    uint32_t timeout = BSP_IIC_TIMEOUT_LOOPS;

    while (I2C_GetFlagStatus(BOARD_OLED_IIC, I2C_FLAG_BUSY) != RESET) {
        if (--timeout == 0U) {
            return 1U;
        }
    }

    return 0U;
}

/* 传输异常后释放总线并清除错误标志，便于下一次重新通信 */
static void iic_bus_recover(void)
{
    I2C_GenerateSTOP(BOARD_OLED_IIC, ENABLE);
    I2C_ClearFlag(BOARD_OLED_IIC, I2C_FLAG_AF);
    I2C_ClearFlag(BOARD_OLED_IIC, I2C_FLAG_BERR);
    I2C_ClearFlag(BOARD_OLED_IIC, I2C_FLAG_ARLO);
    I2C_ClearFlag(BOARD_OLED_IIC, I2C_FLAG_OVR);
}

/* 传输异常后释放总线并返回错误码 */
static uint8_t iic_abort(uint8_t code)
{
    iic_bus_recover();
    return code;
}

static void iic_async_finish(uint8_t err)
{
    DMA_Cmd(DMA1_Channel4, DISABLE);
    I2C_DMACmd(BOARD_OLED_IIC, DISABLE);
    I2C_ITConfig(BOARD_OLED_IIC, I2C_IT_EVT | I2C_IT_ERR | I2C_IT_BUF, DISABLE);
    I2C_GenerateSTOP(BOARD_OLED_IIC, ENABLE);
    if (err != 0U) {
        I2C_ClearFlag(BOARD_OLED_IIC, I2C_FLAG_AF);
        I2C_ClearFlag(BOARD_OLED_IIC, I2C_FLAG_BERR);
        I2C_ClearFlag(BOARD_OLED_IIC, I2C_FLAG_ARLO);
        I2C_ClearFlag(BOARD_OLED_IIC, I2C_FLAG_OVR);
    }
    s_async_err = err;
    s_async_state = IIC_ASYNC_IDLE;
}

static void iic_dma_init(void)
{
    DMA_InitTypeDef dma;
    NVIC_InitTypeDef nvic;

    RCC_AHBPeriphClockCmd(RCC_AHBPeriph_DMA1, ENABLE);

    DMA_DeInit(DMA1_Channel4);
    dma.DMA_PeripheralBaseAddr = (uint32_t)&BOARD_OLED_IIC->DATAR;
    dma.DMA_MemoryBaseAddr = 0U;
    dma.DMA_DIR = DMA_DIR_PeripheralDST;
    dma.DMA_BufferSize = 0U;
    dma.DMA_PeripheralInc = DMA_PeripheralInc_Disable;
    dma.DMA_MemoryInc = DMA_MemoryInc_Enable;
    dma.DMA_PeripheralDataSize = DMA_PeripheralDataSize_Byte;
    dma.DMA_MemoryDataSize = DMA_MemoryDataSize_Byte;
    dma.DMA_Mode = DMA_Mode_Normal;
    dma.DMA_Priority = DMA_Priority_Medium;
    dma.DMA_M2M = DMA_M2M_Disable;
    DMA_Init(DMA1_Channel4, &dma);
    DMA_ITConfig(DMA1_Channel4, DMA_IT_TC | DMA_IT_TE, ENABLE);

    /* 与 WS2812 同为抢占优先级 2（低于 ADC=0 和 USB=1），同组避免互相嵌套竞态 */
    nvic.NVIC_IRQChannel = DMA1_Channel4_IRQn;
    nvic.NVIC_IRQChannelPreemptionPriority = 2U;
    nvic.NVIC_IRQChannelSubPriority = 1U;
    nvic.NVIC_IRQChannelCmd = ENABLE;
    NVIC_Init(&nvic);

    nvic.NVIC_IRQChannel = I2C2_EV_IRQn;
    nvic.NVIC_IRQChannelPreemptionPriority = 2U;
    nvic.NVIC_IRQChannelSubPriority = 1U;
    nvic.NVIC_IRQChannelCmd = ENABLE;
    NVIC_Init(&nvic);

    nvic.NVIC_IRQChannel = I2C2_ER_IRQn;
    nvic.NVIC_IRQChannelPreemptionPriority = 2U;
    nvic.NVIC_IRQChannelSubPriority = 1U;
    nvic.NVIC_IRQChannelCmd = ENABLE;
    NVIC_Init(&nvic);
}

static void iic_apply_config(uint32_t speed)
{
    I2C_InitTypeDef i2c;

    I2C_StructInit(&i2c);
    i2c.I2C_ClockSpeed = speed;
    i2c.I2C_Mode = I2C_Mode_I2C;
    /* PCLK1=72 MHz 时 DutyCycle_2 得到 CCR=60，SCL 恰好 400 kHz */
    i2c.I2C_DutyCycle = I2C_DutyCycle_2;
    i2c.I2C_OwnAddress1 = 0x00U;
    i2c.I2C_Ack = I2C_Ack_Enable;
    i2c.I2C_AcknowledgedAddress = I2C_AcknowledgedAddress_7bit;
    I2C_Init(BOARD_OLED_IIC, &i2c);
    I2C_ITConfig(BOARD_OLED_IIC, I2C_IT_EVT | I2C_IT_ERR | I2C_IT_BUF, DISABLE);
    I2C_DMACmd(BOARD_OLED_IIC, DISABLE);
    I2C_Cmd(BOARD_OLED_IIC, ENABLE);
}

void bsp_iic_init(void)
{
    GPIO_InitTypeDef gpio;

    RCC_APB2PeriphClockCmd(RCC_APB2Periph_GPIOB | RCC_APB2Periph_AFIO, ENABLE);
    RCC_APB1PeriphClockCmd(RCC_APB1Periph_I2C2, ENABLE);

    /* 默认复用即 PB10=SCL / PB11=SDA，切换为复用开漏（依赖外部上拉） */
    GPIO_SetBits(BOARD_OLED_IIC_PORT, BOARD_OLED_IIC_SCL_PIN | BOARD_OLED_IIC_SDA_PIN);
    gpio.GPIO_Pin = BOARD_OLED_IIC_SCL_PIN | BOARD_OLED_IIC_SDA_PIN;
    gpio.GPIO_Speed = GPIO_Speed_50MHz;
    gpio.GPIO_Mode = GPIO_Mode_AF_OD;
    GPIO_Init(BOARD_OLED_IIC_PORT, &gpio);

    s_async_state = IIC_ASYNC_IDLE;
    s_async_err = 0U;
    iic_dma_init();
    iic_apply_config(BOARD_OLED_IIC_SPEED);
}

void bsp_iic_set_speed(uint32_t speed)
{
    bsp_iic_wait_idle(BSP_IIC_ASYNC_TIMEOUT_MS);
    iic_apply_config(speed);
}

uint8_t bsp_iic_write(uint8_t addr, const uint8_t *buf, uint16_t len)
{
    uint16_t i;

    bsp_iic_wait_idle(BSP_IIC_ASYNC_TIMEOUT_MS);
    I2C_ITConfig(BOARD_OLED_IIC, I2C_IT_EVT | I2C_IT_ERR | I2C_IT_BUF, DISABLE);
    I2C_DMACmd(BOARD_OLED_IIC, DISABLE);

    if (iic_wait_idle() != 0U) {
        return iic_abort(1U);
    }

    I2C_GenerateSTART(BOARD_OLED_IIC, ENABLE);
    if (iic_wait_event(I2C_EVENT_MASTER_MODE_SELECT) != 0U) {
        return iic_abort(2U);
    }

    I2C_Send7bitAddress(BOARD_OLED_IIC, addr, I2C_Direction_Transmitter);
    if (iic_wait_event(I2C_EVENT_MASTER_TRANSMITTER_MODE_SELECTED) != 0U) {
        return iic_abort(3U);
    }

    for (i = 0U; i < len; i++) {
        if (iic_wait_event(I2C_EVENT_MASTER_BYTE_TRANSMITTING) != 0U) {
            return iic_abort(4U);
        }
        I2C_SendData(BOARD_OLED_IIC, buf[i]);
    }

    /* 有数据时需要等最后一字节真正移出，再发 STOP */
    if (len != 0U) {
        if (iic_wait_event(I2C_EVENT_MASTER_BYTE_TRANSMITTED) != 0U) {
            return iic_abort(5U);
        }
    }

    I2C_GenerateSTOP(BOARD_OLED_IIC, ENABLE);
    return 0U;
}

uint8_t bsp_iic_write_async(uint8_t addr, const uint8_t *buf, uint16_t len)
{
    if (s_async_state != IIC_ASYNC_IDLE) {
        return 1U;
    }
    if ((buf == 0) || (len == 0U)) {
        return 2U;
    }
    if (I2C_GetFlagStatus(BOARD_OLED_IIC, I2C_FLAG_BUSY) != RESET) {
        return 3U;
    }

    DMA_Cmd(DMA1_Channel4, DISABLE);
    DMA_ClearFlag(DMA1_FLAG_GL4 | DMA1_FLAG_TC4 | DMA1_FLAG_HT4 | DMA1_FLAG_TE4);
    DMA1_Channel4->MADDR = (uint32_t)buf;
    DMA_SetCurrDataCounter(DMA1_Channel4, len);

    s_async_addr = addr;
    s_async_err = 0U;
    s_async_start_ms = bsp_millis();
    s_async_state = IIC_ASYNC_WAIT_SB;

    I2C_ITConfig(BOARD_OLED_IIC, I2C_IT_BUF, DISABLE);
    I2C_ITConfig(BOARD_OLED_IIC, I2C_IT_EVT | I2C_IT_ERR, ENABLE);
    I2C_GenerateSTART(BOARD_OLED_IIC, ENABLE);
    return 0U;
}

static uint32_t irq_save(void)
{
    uint32_t gintenr;
    __asm volatile ("csrr %0, 0x800" : "=r" (gintenr));
    __disable_irq();
    return gintenr;
}

static void irq_restore(uint32_t gintenr)
{
    __asm volatile ("csrs 0x800, %0" : : "r" (gintenr & 0x88U));
}

void bsp_iic_poll(void)
{
    if (s_async_state == IIC_ASYNC_IDLE) {
        return;
    }
    if ((uint32_t)(bsp_millis() - s_async_start_ms) >= BSP_IIC_ASYNC_TIMEOUT_MS) {
        uint32_t irq = irq_save();
        if (s_async_state != IIC_ASYNC_IDLE) {
            iic_async_finish(5U);
        }
        irq_restore(irq);
    }
}

uint8_t bsp_iic_is_busy(void)
{
    return (s_async_state != IIC_ASYNC_IDLE) ? 1U : 0U;
}

uint8_t bsp_iic_take_error(void)
{
    uint8_t err = s_async_err;

    s_async_err = 0U;
    return err;
}

void bsp_iic_wait_idle(uint32_t timeout_ms)
{
    uint32_t start = bsp_millis();
    uint32_t loops = BSP_IIC_TIMEOUT_LOOPS;

    while (s_async_state != IIC_ASYNC_IDLE) {
        bsp_iic_poll();
        if (((uint32_t)(bsp_millis() - start) >= timeout_ms) || (--loops == 0U)) {
            uint32_t irq = irq_save();
            if (s_async_state != IIC_ASYNC_IDLE) {
                iic_async_finish(5U);
            }
            irq_restore(irq);
            break;
        }
    }
}

void I2C2_EV_IRQHandler(void) __attribute__((interrupt("WCH-Interrupt-fast")));
void I2C2_EV_IRQHandler(void)
{
    uint16_t sr1 = BOARD_OLED_IIC->STAR1;

    switch (s_async_state) {
    case IIC_ASYNC_WAIT_SB:
        if ((sr1 & 0x0001U) != 0U) {
            I2C_Send7bitAddress(BOARD_OLED_IIC, s_async_addr, I2C_Direction_Transmitter);
            s_async_state = IIC_ASYNC_WAIT_ADDR;
        }
        break;

    case IIC_ASYNC_WAIT_ADDR:
        if ((sr1 & 0x0002U) != 0U) {
            volatile uint16_t sr2 = BOARD_OLED_IIC->STAR2;
            (void)sr2;
            /* 清 ADDR 后交由 DMA 搬运，关闭 EVT 中断避免 TXE/BTF 反复打断 CPU */
            I2C_ITConfig(BOARD_OLED_IIC, I2C_IT_EVT, DISABLE);
            s_async_state = IIC_ASYNC_WAIT_DMA;
            I2C_DMACmd(BOARD_OLED_IIC, ENABLE);
            DMA_Cmd(DMA1_Channel4, ENABLE);
        }
        break;

    case IIC_ASYNC_WAIT_BTF:
        if ((sr1 & 0x0004U) != 0U) {
            iic_async_finish(0U);
        }
        break;

    case IIC_ASYNC_IDLE:
    case IIC_ASYNC_WAIT_DMA:
    default:
        I2C_ITConfig(BOARD_OLED_IIC, I2C_IT_EVT, DISABLE);
        break;
    }
}

void I2C2_ER_IRQHandler(void) __attribute__((interrupt("WCH-Interrupt-fast")));
void I2C2_ER_IRQHandler(void)
{
    uint8_t err = 1U;

    if (I2C_GetFlagStatus(BOARD_OLED_IIC, I2C_FLAG_AF) != RESET) {
        err = 2U;
    } else if (I2C_GetFlagStatus(BOARD_OLED_IIC, I2C_FLAG_BERR) != RESET) {
        err = 3U;
    } else if (I2C_GetFlagStatus(BOARD_OLED_IIC, I2C_FLAG_ARLO) != RESET) {
        err = 6U;
    }
    iic_async_finish(err);
}

void DMA1_Channel4_IRQHandler(void) __attribute__((interrupt("WCH-Interrupt-fast")));
void DMA1_Channel4_IRQHandler(void)
{
    if (DMA_GetITStatus(DMA1_IT_TC4) != RESET) {
        DMA_ClearITPendingBit(DMA1_IT_TC4);
        DMA_Cmd(DMA1_Channel4, DISABLE);
        I2C_DMACmd(BOARD_OLED_IIC, DISABLE);
        /* 必须等最后一字节真正移出（BTF=1）再发 STOP，避免截断末字节 */
        if ((BOARD_OLED_IIC->STAR1 & 0x0004U) != 0U) {
            iic_async_finish(0U);
        } else {
            s_async_state = IIC_ASYNC_WAIT_BTF;
            I2C_ITConfig(BOARD_OLED_IIC, I2C_IT_EVT, ENABLE);
        }
    }
    if (DMA_GetITStatus(DMA1_IT_TE4) != RESET) {
        DMA_ClearITPendingBit(DMA1_IT_TE4);
        iic_async_finish(4U);
    }
}
