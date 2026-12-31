# 3D 模型与结构图纸

本目录包含 O1C 磁轴小键盘外壳所需的 3D 模型文件及配套屏幕 2D 图纸。

## 文件清单

| 文件名 | 格式 | 说明 |
| :--- | :--- | :--- |
| `TOP.SLDPRT` | SolidWorks 零件 | 上盖源文件（可用于二次修改） |
| `TOP.STL` | STL | 上盖 3D 打印文件 |
| `Ground.SLDPRT` | SolidWorks 零件 | 底板源文件（可用于二次修改） |
| `Ground.STEP` | STEP | 底板通用交换格式（可用于 CNC / 3D 打印 / 二次修改） |
| `旋钮` | STL | 适配的 EC11 编码器梅花旋钮打印文件 |
| `Screen.dwg` | AutoCAD DWG | 所用 OLED 屏幕的 2D 图纸（包含引脚定义） |

## 配件与组装说明

- **紧固件**：需使用 **4 颗 M3 × 8 mm 自攻螺丝** 固定上盖与底板。
- **EC11 旋钮**：样式无硬性要求，可根据个人喜好自行更换适配 EC11 轴径的旋钮。

## 开源模型致谢
- `TOP.SLDPRT`,`Ground.SLDPRT`均由xpqqgg设计
- `旋钮` 修改自 MakerWorld 开源模型：
  [EC11 旋转编码器梅花旋钮](https://makerworld.com.cn/zh/models/2489989-ec11-xuan-zhuan-bian-ma-qi-mei-hua-xuan-niu?from=search#profileId-2848319)（遵循原作者模型许可协议）。
