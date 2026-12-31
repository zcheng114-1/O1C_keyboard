# O1C Magnetic Keypad

基于 **CH32V307WCU6** 的 4 键霍尔磁轴小键盘开源工程，支持 Rapid Trigger、1000 / 8000 Hz USB 回报率切换、128×32 OLED 离线图片/GIF 播放，以及免 SWD 的 USB 固件升级（OTA）。配套提供基于 **Rust (`eframe` / `hidapi`)** 的高性能原生上位机 **`O1C Studio`**。

> [!NOTE]
> **AI 辅助开发声明**：本项目中固件与上位机编写大量使用 Vibe Coding，测试下来仅保证功能正常可用。

## 目录结构

```text
.
├── firmware/           # CH32V307WCU6 下位机工程（MounRiver Studio）
│   ├── User/           # 应用层、BSP、USB 协议栈、OLED 显示与 OTA 逻辑
│   ├── Ld/             # 链接脚本（256 KB Flash + 64 KB RAM）
│   ├── hex/            # 预编译固件产物（CH32V307WCU.hex，含 O1C_OTA1 标记）
│   └── Core/ Debug/ Peripheral/ Startup/   # WCH 官方库与启动文件
├── host/               # O1C Studio 原生上位机源码（Rust / eframe / hidapi）
│   ├── src/
│   │   ├── app/        # 6 页签主界面、参数动作、4:1 图片裁剪弹窗
│   │   ├── core/       # 64 B HID/MD 协议、MED1 媒体编解码、Intel HEX & OTA 校验
│   │   ├── service/    # 独立线程 HID 通信、媒体传输与 OTA 服务
│   │   └── widgets.rs  # 自定义行程柱、60 fps 波形示波器、俯视键盘与 EC11 控件
│   ├── tests/          # 协议黄金样本、媒体编解码与固件 HEX 单元测试
│   ├── Cargo.toml      # Rust 依赖与 Release LTO 配置
│   └── build_exe.ps1   # Windows 一键编译打包脚本（输出 dist/O1C-Studio.exe）
├── hardware/           # PCB 工程与 Gerber 生产文件
└── 3D-Model/           # 外壳与旋钮 3D 模型
```

## 主要特性

- **磁轴与触发**：4 通道独立触发行程 / 释放行程 / Rapid Trigger 灵敏度 / HID 键码映射，支持一键自动校准与 Flash 掉电保存；EC11 编码器支持自定义按键键码（默认 `Esc`）与旋钮顺/逆时针动作（`上 ↑` / `下 ↓` / `音量 +` / `音量 -`）。
- **高刷 USB 通信**：USBHS 内置 PHY（`PB6/PB7`），三接口复合 HID（Boot 键盘 `EP1` + 64 B Vendor 遥测/控制 `EP2` + 独立 Consumer Control 音量控制 `EP3`），支持 **1000 Hz / 8000 Hz** 回报率切换（无需重新枚举），并行承载传感器流、参数指令与扩展 `MD v1` 协议。
- **OLED 离线媒体**：128×32 SSD1306（I2C2 400 kHz 非阻塞 DMA），支持多资源存储（180 KB / 45 页）、PackBits RLE + 帧间 XOR 差分压缩、A/B 双目录原子提交、板载旋钮菜单切换与回退 `O1C`。
- **O1C Studio 上位机**：
  - 总览与性能：实时 4 路行程柱、60 fps 波形示波器（下 0.0 / 上 3.5 mm）、按键与 EC11 俯视状态、OLED 实时预览。
  - 触发与 RT / 按键映射 / 磁轴校准：独立参数滑块、RT 与回报率快捷开关、点击录制改键与常用音游预设、EC11 按键录制与旋钮方向/音量映射、顺序自动校准向导。
  - OLED 媒体：拖拽导入图片/GIF、交互式 4:1 裁剪弹窗、阈值/抖动/反色/倍速预览、片内 Flash 空间条。
  - 诊断与配置：参数 JSON 导入导出、USB 64 B 协议自检、本地 `.hex` 一键 USB OTA 升级。
- **安全 USB OTA**：先将 `.hex` 暂存至空闲高位媒体页并完成整包 `CRC32` 与 `O1C_OTA1` 合法性标记双重校验，再由纯 SRAM 汇编搬运程序写入 `0x08000000` 并自动软复位（升级过程保留已有媒体资源与用户参数）。

## 硬件概览

| 模块 | 引脚 / 参数 |
| :--- | :--- |
| MCU | CH32V307WCU6（144 MHz，256 KB Flash / 64 KB RAM） |
| USB | `PB6` (DM) / `PB7` (DP)，VID `0x0483` / PID `0x0381` |
| OLED | I2C2 `PB10` (SCL) / `PB11` (SDA) / `PB12` (RES)，128×32 SSD1306 |
| EC11 编码器 | `PC6` / `PC7`（TIM3 四倍频，15 脉冲 / 30 定位，2 计数/步），按键 `PB4` |
| RGB LED | `PB15`，4 × WS2812B（CIE 1931 感知亮度曲线 + 333 Hz 16-bit Sigma-Delta 抖动调光） |

### Flash 分区

| 地址范围 | 大小 | 用途 |
| :--- | :--- | :--- |
| `0x08000000 – 0x0800FFFF` | 64 KB | 应用固件区（含 `O1C_OTA1` 标记与 SRAM OTA Stub） |
| `0x08010000 – 0x08011FFF` | 8 KB | 媒体 A/B 双备份目录（2 × 4 KB） |
| `0x08012000 – 0x0803EFFF` | 180 KB | 媒体数据区（45 × 4 KB） |
| `0x0803F000 – 0x0803FFFF` | 4 KB | 按键/校准/回报率用户参数页 |

## 构建与运行

### 下位机（MounRiver Studio）

1. 使用 MounRiver Studio 导入 `firmware/` 目录。
2. 首次构建建议先执行 **Refresh → Clean → Build**，确认 `User/app/fw_update.c` 参与编译。
3. 首次烧录请通过 WCH-Link（SWD）或原生 `BOOT0` + `PB6/PB7`（`WCHISPTool`）烧录；之后可直接在 `O1C Studio → 诊断与配置` 中选择 `.hex` 完成 USB OTA 升级。

> 注意：请确保用于 USB OTA 升级的 `.hex` 固件同样包含 `fw_update.c`（携带 `O1C_OTA1` 标记），上位机与下位机均会对此进行校验。

### 上位机（Rust stable，Windows 需 MSVC Build Tools）

```powershell
cd host
cargo test              # 运行协议、媒体编解码与 HEX 校验单元测试
cargo run --release     # 直接运行 O1C Studio
```

打包为 Windows 独立可执行程序：

```powershell
cd host
.\build_exe.ps1
```

打包完成后产物位于 `host/dist/O1C-Studio.exe`（单文件原生程序，无需 Python 环境）。

## 授权协议

- 本项目原创内容（`firmware/User/`、`host/` 及原创结构/图纸）采用 **[CC BY-NC-SA 4.0](LICENSE)**（署名-非商业性使用-相同方式共享 4.0 国际）协议发布：**允许学习、制作、修改与非商业分享，严禁用于任何商业用途**，衍生作品须署名并以相同协议开源。
- 第三方部分：
  - `firmware/Core/`、`firmware/Debug/`、`firmware/Peripheral/`、`firmware/Startup/` 来自南京沁恒微电子（WCH），保留其原始版权与许可声明。
  - 第三方 3D 模型（如 MakerWorld 的 EC11 旋钮）遵循原作者协议。
- 本项目严禁用于商业行为
