#ifndef MEDIA_PLAYER_H
#define MEDIA_PLAYER_H

#include <stdint.h>

typedef enum {
    MEDIA_PLAYER_IDLE = 0,
    MEDIA_PLAYER_PLAYING,
    MEDIA_PLAYER_HOLD,      /* 静态图片或有限循环播放结束保持末帧 */
    MEDIA_PLAYER_ERROR
} MediaPlayerState_t;

void MediaPlayer_Init(void);
void MediaPlayer_Task(void);

/* 选中的资源或播放开关变化时调用，立即重载或恢复 O1C */
void MediaPlayer_NotifyConfigChanged(void);

MediaPlayerState_t MediaPlayer_GetState(void);
uint8_t MediaPlayer_IsBad(void);
uint8_t MediaPlayer_IsTakingMain(void);

#endif
