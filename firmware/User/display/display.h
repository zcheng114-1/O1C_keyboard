#ifndef DISPLAY_H
#define DISPLAY_H

#include <stdint.h>

void display_init(void);

/* 启动界面：左上角固定 "Booting..."，中间显示当前初始化项，底部进度条 */
void display_boot_begin(void);
void display_boot_step(uint8_t step, uint8_t total, const char *name);
void display_boot_done(void);

/* 主页：中央 O1C */
void display_main_screen(void);

/* CONFIG 菜单：selected 为高亮项，items/count 为菜单内容 */
void display_menu_screen(uint8_t selected, const char *const *items, uint8_t count);

/* 设置页：中间显示数值 / 速率，底部提示短按确定 */
void display_brightness_screen(uint8_t value);
void display_rate_screen(uint16_t rate_hz);

/* RT 设置页：field 0=总开关、1..4=通道；sens_steps 为 0.1 mm 步进值 */
void display_rt_screen(uint8_t enabled, uint8_t field, const uint16_t *sens_steps);

/* 校准曲线采样点数：右侧图形区宽度（x=时间） */
#define DISPLAY_CAL_CURVE_POINTS 64U

/* 磁轴校准页：channel 0..3，height_mm10 为 0.1 mm 单位，curve 为 0..31 的屏幕纵坐标 */
void display_cal_screen(uint8_t channel, const char *status, uint8_t active,
                        uint16_t height_mm10, const uint8_t *curve);

/* 校准退出确认页：keep=1 保留当前校准，0 放弃并恢复进入校准页前的标定 */
void display_cal_exit_screen(uint8_t keep);

/* 媒体设置页：idx 为当前 0-based 下标，count 为有效资源总数 */
void display_media_screen(uint8_t idx, uint8_t count, const char *label,
                          uint8_t play_on, uint8_t bad);

#ifdef DEBUG_OLED_ADC_VIEW
/* 调试页：4 通道滤波后原始 ADC（0..4095）与实测引脚电压（mV，按 VDDA=3.300V） */
void display_adc_debug_screen(const uint16_t adc_raw[4], const uint16_t mv[4]);
#endif

/* 熄屏/唤醒：熄屏发送 display off 并清空显存，唤醒发送 display on */
void display_screen_off(void);
void display_screen_on(void);

/* 强制下一次整屏刷新（唤醒后使用） */
void display_force_full(void);

/* 直接提交 512 B SSD1306 页格式整帧（非阻塞 DMA 刷新，供媒体播放器使用） */
void display_blit_frame(const uint8_t *frame512);

/* 查询非阻塞刷新是否仍在进行 / 是否有挂起待刷帧 */
uint8_t display_is_busy(void);
uint8_t display_has_pending(void);

void display_task(void);
void display_flush(void);
#endif
