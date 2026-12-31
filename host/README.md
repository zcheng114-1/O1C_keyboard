# O1C Studio — CH32V307 磁轴键盘上位机（Rust 重构版）

![总览与性能](docs/screenshots/01-overview.png)

当前目录是独立隔离的 Rust 重构工程，主程序是纯 Rust 原生桌面应用（`eframe/egui`）。界面、六页功能、HID 协议、OLED 媒体编码、磁轴校准、配置备份和 USB OTA 均按原 PySide6 版 O1C Studio 的逻辑重构；原 Python 文件留在上一级目录作协议/媒体黄金样本来源，旧 Tkinter 版不迁移。

## 直接运行

- 可发布压缩包：`release\O1C-Studio-v0.1.0-windows-x64.zip`（约 5.2 MB，仅含 exe、使用说明、许可提示和截图，可直接分发）。
- 裸程序：`dist\O1C-Studio.exe`（Windows 10/11 64 位，约 7.4 MB，无需 Python、PySide6 或 WebView）。
- 插入设备后自动枚举并连接：VID `0x0483` / PID `0x0381` / Usage Page `0xFF00` / Usage `0x0001`；无设备时每 350 ms 在后台重试。
- 窗口默认 `1180×740`，最小 `1020×660`；深色仪器主题和系统 Segoe UI / 微软雅黑 / Cascadia Mono / Consolas 字体来自原界面。
- 开发运行：在 `Rust_O1C` 目录执行 `cargo run --release`。

| 页面 | 保留的功能 |
|---|---|
| 总览与性能 | 四路实时行程柱、触发/释放线、四项实时指标、1000/8000 Hz 与 RT 快捷按钮、四键俯视 + EC11 状态图、OLED 模拟屏、60 fps / 180 样本四通道示波器（暂停、清空） |
| 触发与 RT | 四通道 Press / Release / RT 灵敏度滑条与数值框、Press > Release 约束、CH1 同步到全部、设备回读、即时写 RAM、写入并保存 Flash、回报率 |
| 按键映射 | 5 组快捷预设、实体按下亮起的键帽预览、点击录制电脑按键、手动输入与校验、即时改键 |
| 磁轴校准 | 四通道状态徽章、行程读数与原始进度条、单通道自动校准、四通道顺序队列、中止、清除单通道/全部 |
| OLED 媒体 | 128×32 实时点阵预览、帧滑条、磷光色/网格、PNG/JPG/BMP/GIF/WebP 导入、拖放、内置 DEMO、覆盖/居中裁剪弹窗（8 手柄、4:1 锁定、数值框、实时 OLED 预览）、RLE/差分/RAW MED1 编码、抖动/反色/阈值/倍速/循环、上传进度、45 页 Flash 图、资源表、播放/停止/删除 |
| 诊断与配置 | 设备/协议信息、JSON 配置导出导入（保持原版字段）、Intel HEX OTA 校验与升级、确认/进度/自动重连、5 步实机协议自检、带时间戳日志 |

### 原版中容易弄错、现已保留的逻辑

- 遥测/校准的界面通道到固件槽位映射是 `UI_TO_FW_SLOT = (3, 0, 1, 2)`；按下/释放、RT 灵敏度、键码写入命令则按界面序号直发。两边不能“统一”。
- 滑条/数值、RT、键位改动的生效方式是**即时写设备 RAM**；只有「写入并保存 Flash」或顶栏「保存到 Flash」才发 `0x20` commit。
- 保存帧顺序：Press/Release 8 帧 → 键码 4 帧 → RT 开关 → RT 灵敏度 4 帧 → 回报率 → commit，帧间 6 ms。
- 校准队列由遥测 `cal_status / cal_active_slot / cal_valid_mask` 推进和报错；清除全部有确认框，中止仍按原版发 slot 0。
- MED1 头、帧表、PackBits 风格 RLE、XOR 差分、SSD1306 页打包、CRC32、Intel HEX 校验、CRC-16/CCITT-FALSE 与 MD 帧均按字节兼容。
- 128×32 图像管线的 Lanczos/Floyd-Steinberg 实现了 Pillow 12.3.0 固定点兼容端口；金样矩阵（PNG/BMP/WebP/GIF/动画 GIF/动画 WebP）逐字节一致。

## 构建

需要 stable Rust（已用 Rust 1.98 验证）、Windows MSVC 构建工具，以及可访问 crates.io 下载依赖。

```powershell
cd 'D:\Desktop\host (2)\Rust_O1C'
.\build_exe.ps1
```

脚本在 `Rust_O1C` 内执行 `cargo build --release --bin O1C-Studio`，将 `target\release\O1C-Studio.exe` 复制为 `dist\O1C-Studio.exe`。也可双击 `build_exe.bat`。

工程为单一 Rust package（库 `o1c_studio` + 可执行文件 `O1C-Studio`）：

```text
src/
  core/      protocol / keycode / media / firmware  纯逻辑，无 GUI 依赖
  service/   hidapi 后台读循环、MD RPC、上传、OTA、自检
  app/       egui 应用状态、六个页面、对话框与裁剪画布
  theme.rs, widgets.rs    原版配色和自绘控件
tests/  73 个测试 + Python 生成的金样与素材
```

## 测试

```powershell
cargo test
```

当前共 73 个测试通过：11 个 Rust 应用状态/裁剪测试、19 个协议与键码黄金测试、16 个 MED1 基础黄金测试、12 个图像/动画转换黄金测试、15 个 HEX/OTA 黄金测试。黄金数据由原 Python 模块实际执行生成，源文件哈希与生成脚本保留在 `tests/fixtures/`。

无真实键盘时可验证协议字节、媒体转换、HEX 校验、裁剪交互与离屏页面截图。校准队列、Flash commit、媒体上传/播放和 OTA 的最终硬件行为仍需在 CH32V307WCU 设备上走一遍。

## 页面截图

`docs/screenshots/` 中有 Release 二进制生成的全部六个默认页面、合成遥测下的活动状态和裁剪弹窗截图。

## 维护者 QA 环境变量（正常使用无需设置）

- `O1C_START_TAB=0..5`：启动到指定页签；
- `O1C_QA_WINDOW_SIZE=1020x660`：用最小窗口验证布局；
- `O1C_QA_SHOT_FILE=<png>` + `O1C_QA_SHOT_PASS=2`：应用内自截图后退出（用于截图回归）；
- `O1C_QA_SIM_TELEMETRY=1`：注入合成 v6 遥测（8000 Hz、Z/C 按下、3/4 已校准）；
- `O1C_QA_MEDIA_FILE=<path>`、`O1C_QA_OPEN_CROP=1`：打开测试图片并进入裁剪弹窗。

## 遗留 Python 对照

- 上一级目录的 `o1c_studio.py` / `ui_widgets.py` / `device_service.py`：原 PySide6 界面与设备服务，作为行为对照。
- 上一级目录的 `vendor_hid_protocol.py` / `media_codec.py` / `hex_firmware.py`：协议金样的生成参考。
- 上一级目录的 `osu_keyboard_gui.py`：更早的 Tkinter 窗口，不在本次重构范围。
- 上一级目录的 `media_tool.py` / `test_usb_protocol.py`：原命令行工具/实机测试脚本，可继续用于对照排查。