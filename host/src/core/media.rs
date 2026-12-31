//! MED1 单色帧资源编解码与图片转换管线（media_codec.py 的 Rust 移植）。
//!
//! 本模块不依赖 GUI：提供 PackBits 风格 RLE、SSD1306 页格式打包、MED1 资源构建
//! （40 字节头 + 16 字节帧表项 + 负载，与固件 media_store.c / media_player.c 一致）、
//! 内置 16 帧 DEMO、裁剪辅助，以及 PNG/JPG/BMP/GIF/WebP -> RGBA -> 灰度 ->
//! Lanczos -> 阈值或 Floyd-Steinberg 抖动 -> SSD1306 帧的转换管线。
//!
//! 与 Pillow 12.3.0 的逐字节对齐（见 tests/media_* 的 golden）：
//!   * RGBA -> L 使用 Pillow 的定点公式 (r*19595 + g*38470 + b*7471 + 0x8000) >> 16，
//!     忽略 alpha 通道（与 Image.convert("L") 一致）。
//!   * Lanczos 缩放复刻 Pillow ImagingResample 的 8bpc 定点算法（22 位精度系数，
//!     先水平后垂直，边界裁剪与权重归一化一致）。
//!   * Floyd-Steinberg 抖动复刻 Pillow Convert.c 的 tobilevel 整数误差扩散。
//!   * 动画 GIF 的 disposal / transparency 合成复刻 Pillow GifImagePlugin 的行为
//!     （含 sticky disposal_method、透明索引、背景填充以及先 alpha_composite 到
//!     不透明黑色画布再裁剪的累加逻辑）。
//!
//! 实测（tests/fixtures/media_goldens.json，Pillow 12.3.0）：
//!   * 25 个 convert_media_file golden（PNG/BMP/无损 WebP/GIF/动画 GIF/动画 WebP，
//!     覆盖 cover/contain、crop、invert、threshold、dither、速度缩放、max_frames）
//!     与 Python 输出逐字节相同：0 字节差异；Lanczos 与 Floyd-Steinberg 无像素差。
//!   * media_sample_rgb.jpg 上 zune-jpeg 与 Pillow/libjpeg-turbo 解码的 RGBA
//!     0/24576 个通道采样有差异，512 字节帧与 MED1 也完全相同。
//!
//! 仍然存在的边界差异：
//!   * JPEG 解码器不同（zune-jpeg vs libjpeg-turbo），其它 JPEG 可能有个别像素差。
//!   * APNG 仅按首帧处理（Pillow 会当作动画）；要求支持的是动画 GIF。
//!   * 截断/畸形的 GIF 由 gif crate 与 Pillow 的容错策略不同。
//!   * GIF 帧矩形超出逻辑屏幕时本实现裁到屏幕内（Pillow 会扩大画布）。

use std::io::Cursor;
use std::path::Path;

use image::{AnimationDecoder, ImageDecoder, ImageFormat, RgbaImage};
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const MEDIA_ASSET_MAGIC: [u8; 4] = *b"MED1";
pub const MEDIA_ASSET_VERSION: u8 = 1;
pub const MEDIA_ASSET_TYPE_IMAGE: u8 = 1;
pub const MEDIA_ASSET_TYPE_GIF: u8 = 2;
pub const MEDIA_FRAME_WIDTH: usize = 128;
pub const MEDIA_FRAME_HEIGHT: usize = 32;
pub const MEDIA_FRAME_BYTES: usize = 512;
pub const MEDIA_FRAME_FLAG_DELTA: u16 = 0x0001;
pub const MEDIA_FRAME_FLAG_RAW: u16 = 0x0002;
/// MED1 头固定为 40 字节（36 字节头 + 4 字节 CRC32）。
pub const MEDIA_HEADER_BYTES: usize = 40;
/// 每个帧表项 16 字节：<IHHHIH>。
pub const MEDIA_FRAME_TABLE_ENTRY_BYTES: usize = 16;
/// 默认动画帧数上限（convert_media_file 的 max_frames）。
pub const MEDIA_MAX_FRAMES: usize = 180;

/// 媒体编解码错误。Display 文本与 Python 参考实现的主要报错一致。
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum MediaError {
    #[error("至少需要 1 帧数据")]
    NoFrames,
    #[error("frame[{index}] length {len} != 512")]
    FrameLength { index: usize, len: usize },
    #[error("RLE literal overrun")]
    RleLiteralOverrun,
    #[error("RLE repeat overrun")]
    RleRepeatOverrun,
    #[error("RLE decoded length {got} != {expected}")]
    RleLengthMismatch { got: usize, expected: usize },
    #[error("无法读取媒体文件：{0}")]
    Io(String),
    #[error("无法解码图片：{0}")]
    Image(String),
    #[error("{0}")]
    Invalid(String),
}

impl From<std::io::Error> for MediaError {
    fn from(value: std::io::Error) -> Self {
        MediaError::Io(value.to_string())
    }
}

impl From<image::ImageError> for MediaError {
    fn from(value: image::ImageError) -> Self {
        MediaError::Image(value.to_string())
    }
}

/// MED1 资源包，字段与 Python media_codec.EncodedAsset 一一对应。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncodedAsset {
    /// 完整 MED1 字节（含 40 字节头、帧表与负载）。
    pub data: Vec<u8>,
    /// 1 = IMAGE，2 = GIF。
    pub asset_type: u8,
    /// 经过大写 + 可打印 ASCII 过滤 + 截断 8 字符后的标签。
    pub label: String,
    pub frame_count: usize,
    pub loop_count: u16,
    /// 占用 4096 字节 Flash 页数。
    pub pages: usize,
    /// 从头到负载末尾（data 全量）的 CRC32。
    pub crc32: u32,
    /// frame_count * 512。
    pub raw_bytes: usize,
    pub rle_frames: usize,
    pub delta_frames: usize,
    pub raw_frames: usize,
    /// 每帧 512 字节 SSD1306 页格式预览。
    pub preview_frames: Vec<Vec<u8>>,
    /// 每帧延时（毫秒，已按 [15, 65535] 约束）。
    pub frame_delays_ms: Vec<u32>,
}

/// PackBits 风格 RLE 编码：0x00..0x7F 为原始段（长度 1..128），0x80..0xFF 为重复段
/// （长度 1..128）。逐字节复刻 media_codec.rle_encode。
pub fn rle_encode(data: &[u8]) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::with_capacity(data.len() / 2 + 8);
    let n = data.len();
    let mut i = 0usize;
    while i < n {
        let mut run = 1usize;
        while i + run < n && run < 128 && data[i + run] == data[i] {
            run += 1;
        }
        if run >= 3 {
            out.push(0x80 | (run - 1) as u8);
            out.push(data[i]);
            i += run;
            continue;
        }
        let lit_start = i;
        i += 1;
        while i < n && (i - lit_start) < 128 {
            let mut r = 1usize;
            while i + r < n && r < 3 && data[i + r] == data[i] {
                r += 1;
            }
            if r >= 3 {
                break;
            }
            i += 1;
        }
        out.push((i - lit_start - 1) as u8);
        out.extend_from_slice(&data[lit_start..i]);
    }
    out
}

/// RLE 解码。expected_len 默认应为 MEDIA_FRAME_BYTES (512)。
pub fn rle_decode(src: &[u8], expected_len: usize) -> Result<Vec<u8>, MediaError> {
    let mut out: Vec<u8> = Vec::with_capacity(expected_len);
    let mut i = 0usize;
    let n = src.len();
    while i < n {
        let ctrl = src[i];
        i += 1;
        let cnt = (ctrl & 0x7F) as usize + 1;
        if ctrl & 0x80 == 0 {
            if i + cnt > n {
                return Err(MediaError::RleLiteralOverrun);
            }
            out.extend_from_slice(&src[i..i + cnt]);
            i += cnt;
        } else {
            if i >= n {
                return Err(MediaError::RleRepeatOverrun);
            }
            out.resize(out.len() + cnt, src[i]);
            i += 1;
        }
    }
    if out.len() != expected_len {
        return Err(MediaError::RleLengthMismatch {
            got: out.len(),
            expected: expected_len,
        });
    }
    Ok(out)
}

/// 以默认 512 字节帧长解码 RLE。
pub fn rle_decode_frame(src: &[u8]) -> Result<Vec<u8>, MediaError> {
    rle_decode(src, MEDIA_FRAME_BYTES)
}

/// 将 128x32 行优先的 0/1 像素（长度 4096）打包为 512 字节 SSD1306 页格式。
/// 页内 bit0 是最上面一行。非零像素视为 1（与 Python 真值判断一致）。
/// 长度不是 4096 时会 panic（调用方应保证尺寸）。
pub fn pack_ssd1306_page_frame(mono_pixels_128x32: &[u8]) -> Vec<u8> {
    assert_eq!(
        mono_pixels_128x32.len(),
        MEDIA_FRAME_WIDTH * MEDIA_FRAME_HEIGHT,
        "mono pixel buffer must be 128x32 (4096 bytes)"
    );
    let mut buf = vec![0u8; MEDIA_FRAME_BYTES];
    for page in 0..4usize {
        let base = page * 128;
        for x in 0..128usize {
            let mut b = 0u8;
            for bit in 0..8usize {
                if mono_pixels_128x32[(page * 8 + bit) * 128 + x] != 0 {
                    b |= 1 << bit;
                }
            }
            buf[base + x] = b;
        }
    }
    buf
}

/// pack_ssd1306_page_frame 的逆变换，返回 4096 个 0/1 像素；长度不对返回 None。
pub fn unpack_ssd1306_page_frame(frame512: &[u8]) -> Option<Vec<u8>> {
    if frame512.len() != MEDIA_FRAME_BYTES {
        return None;
    }
    let mut mono = vec![0u8; MEDIA_FRAME_WIDTH * MEDIA_FRAME_HEIGHT];
    for page in 0..4usize {
        for x in 0..128usize {
            let b = frame512[page * 128 + x];
            for bit in 0..8usize {
                if b & (1 << bit) != 0 {
                    mono[(page * 8 + bit) * 128 + x] = 1;
                }
            }
        }
    }
    Some(mono)
}

/// 标签清洗：大写 -> 仅保留可打印 ASCII (32..127) -> 取前 8 个字符 -> 空则 "ASSET"。
fn clean_label(label: &str) -> String {
    let cleaned: String = label
        .to_uppercase()
        .chars()
        .filter(|c| (' '..='~').contains(c))
        .take(8)
        .collect();
    if cleaned.is_empty() {
        "ASSET".to_string()
    } else {
        cleaned
    }
}

/// 构建 MED1 资源包。frames 为 (512 字节 SSD1306 帧, 延时毫秒) 列表。
///
/// 压缩选择与 Python 完全一致：先尝试整帧 RLE（严格小于 512 才用），否则 RAW；
/// 对第 2 帧起再尝试与前一帧 XOR 后的 RLE（严格小于当前 best 才换成 DELTA）。
/// 延时按 max(15, min(65535, delay or 100)) 约束。
pub fn build_med1_asset(
    frames: &[(Vec<u8>, u32)],
    asset_type: u8,
    label: &str,
    loop_count: u16,
) -> Result<EncodedAsset, MediaError> {
    if frames.is_empty() {
        return Err(MediaError::NoFrames);
    }
    let clean_label = clean_label(label);
    let mut label_bytes = [0u8; 8];
    label_bytes[..clean_label.len()].copy_from_slice(clean_label.as_bytes());

    let frame_count = frames.len();
    let frame_table_offset: u32 = MEDIA_HEADER_BYTES as u32;
    let data_offset: u32 = frame_table_offset + (frame_count as u32) * 16;

    let mut table: Vec<u8> = Vec::with_capacity(frame_count * MEDIA_FRAME_TABLE_ENTRY_BYTES);
    let mut payload: Vec<u8> = Vec::new();
    let mut preview: Vec<Vec<u8>> = Vec::with_capacity(frame_count);
    let mut delays: Vec<u32> = Vec::with_capacity(frame_count);
    let mut prev: Option<&[u8]> = None;
    let mut rle_cnt = 0usize;
    let mut delta_cnt = 0usize;
    let mut raw_cnt = 0usize;

    for (idx, (frame512, delay_ms)) in frames.iter().enumerate() {
        if frame512.len() != MEDIA_FRAME_BYTES {
            return Err(MediaError::FrameLength {
                index: idx,
                len: frame512.len(),
            });
        }
        let decoded_crc = crc32fast::hash(frame512);
        let rle_key = rle_encode(frame512);
        let (mut best_data, mut best_flags): (Vec<u8>, u16) = if rle_key.len() < MEDIA_FRAME_BYTES {
            (rle_key, 0)
        } else {
            (frame512.clone(), MEDIA_FRAME_FLAG_RAW)
        };
        if let Some(p) = prev {
            if p.len() == MEDIA_FRAME_BYTES {
                let xor_buf: Vec<u8> = frame512.iter().zip(p.iter()).map(|(a, b)| a ^ b).collect();
                let rle_delta = rle_encode(&xor_buf);
                if rle_delta.len() < best_data.len() {
                    best_data = rle_delta;
                    best_flags = MEDIA_FRAME_FLAG_DELTA;
                }
            }
        }
        if best_flags & MEDIA_FRAME_FLAG_RAW != 0 {
            raw_cnt += 1;
        } else if best_flags & MEDIA_FRAME_FLAG_DELTA != 0 {
            delta_cnt += 1;
        } else {
            rle_cnt += 1;
        }
        let off = data_offset + payload.len() as u32;
        let raw_delay = if *delay_ms == 0 { 100 } else { *delay_ms };
        let d_ms = raw_delay.clamp(15, 65535) as u16;
        table.extend_from_slice(&off.to_le_bytes());
        table.extend_from_slice(&(best_data.len() as u16).to_le_bytes());
        table.extend_from_slice(&d_ms.to_le_bytes());
        table.extend_from_slice(&best_flags.to_le_bytes());
        table.extend_from_slice(&decoded_crc.to_le_bytes());
        table.extend_from_slice(&0u16.to_le_bytes());
        payload.extend_from_slice(&best_data);
        preview.push(frame512.clone());
        delays.push(d_ms as u32);
        prev = Some(frame512);
    }

    let asset_bytes: u32 = data_offset + payload.len() as u32;
    let mut hdr: Vec<u8> = Vec::with_capacity(36);
    hdr.extend_from_slice(&MEDIA_ASSET_MAGIC);
    hdr.push(MEDIA_ASSET_VERSION);
    hdr.push(asset_type);
    hdr.push(MEDIA_FRAME_WIDTH as u8);
    hdr.push(MEDIA_FRAME_HEIGHT as u8);
    hdr.extend_from_slice(&(frame_count as u16).to_le_bytes());
    hdr.extend_from_slice(&loop_count.to_le_bytes());
    hdr.extend_from_slice(&frame_table_offset.to_le_bytes());
    hdr.extend_from_slice(&data_offset.to_le_bytes());
    hdr.extend_from_slice(&asset_bytes.to_le_bytes());
    hdr.extend_from_slice(&0u16.to_le_bytes()); // reserved/flags
    hdr.extend_from_slice(&label_bytes);
    hdr.extend_from_slice(&0u16.to_le_bytes()); // reserved
    debug_assert_eq!(hdr.len(), 36);

    let mut hasher = crc32fast::Hasher::new();
    hasher.update(&hdr);
    hasher.update(&table);
    hasher.update(&payload);
    let crc = hasher.finalize();

    let mut data: Vec<u8> = Vec::with_capacity(asset_bytes as usize);
    data.extend_from_slice(&hdr);
    data.extend_from_slice(&crc.to_le_bytes());
    data.extend_from_slice(&table);
    data.extend_from_slice(&payload);
    debug_assert_eq!(data.len(), asset_bytes as usize);

    Ok(EncodedAsset {
        data,
        asset_type,
        label: clean_label,
        frame_count,
        loop_count,
        pages: (asset_bytes as usize + 4095) / 4096,
        crc32: crc,
        raw_bytes: frame_count * MEDIA_FRAME_BYTES,
        rle_frames: rle_cnt,
        delta_frames: delta_cnt,
        raw_frames: raw_cnt,
        preview_frames: preview,
        frame_delays_ms: delays,
    })
}

/// 内置 16 帧 128x32 测试动画：边框 + 弹跳球 + 扫描线，每帧 60ms。
/// 逐字节复刻 media_codec.build_demo_asset（含 Python 的浮点取整行为）。
pub fn build_demo_asset(label: &str) -> EncodedAsset {
    let mut frames: Vec<(Vec<u8>, u32)> = Vec::with_capacity(16);
    for f in 0..16usize {
        let mut px = vec![0u8; MEDIA_FRAME_WIDTH * MEDIA_FRAME_HEIGHT];
        for x in 0..128usize {
            px[x] = 1;
            px[31 * 128 + x] = 1;
        }
        for y in 0..32usize {
            px[y * 128] = 1;
            px[y * 128 + 127] = 1;
        }
        let cx = (12.0 + (f as f64 / 15.0) * 104.0) as i32;
        let cy = (16.0 + ((f as f64 / 16.0) * 2.0 * std::f64::consts::PI).sin() * 9.0) as i32;
        for dy in -5i32..=5 {
            for dx in -5i32..=5 {
                if dx * dx + dy * dy <= 25 {
                    let x = cx + dx;
                    let y = cy + dy;
                    if (0..128).contains(&x) && (0..32).contains(&y) {
                        px[(y * 128 + x) as usize] = 1;
                    }
                }
            }
        }
        let lx = (f * 8) % 128;
        for y in 2..30usize {
            px[y * 128 + lx] = 1;
        }
        frames.push((pack_ssd1306_page_frame(&px), 60));
    }
    build_med1_asset(&frames, MEDIA_ASSET_TYPE_GIF, label, 0).expect("demo frames are valid")
}

/// 裁剪框 (x0, y0, x1, y1)，右侧/下侧为开区间。
pub type CropBox = (i32, i32, i32, i32);

/// 将裁剪框规整（反向坐标交换）并约束到 [0,width]x[0,height] 内。
/// 复刻 media_codec.clamp_crop_box：宽/高为 0 或 crop_box 为 None 时返回 None。
pub fn clamp_crop_box(crop_box: Option<CropBox>, width: u32, height: u32) -> Option<CropBox> {
    let (x0, y0, x1, y1) = crop_box?;
    if width == 0 || height == 0 {
        return None;
    }
    let w = width as i64;
    let h = height as i64;
    let mut x0 = x0 as i64;
    let mut y0 = y0 as i64;
    let mut x1 = x1 as i64;
    let mut y1 = y1 as i64;
    if x1 < x0 {
        std::mem::swap(&mut x0, &mut x1);
    }
    if y1 < y0 {
        std::mem::swap(&mut y0, &mut y1);
    }
    x0 = x0.clamp(0, w - 1);
    y0 = y0.clamp(0, h - 1);
    x1 = x1.min(w).max(x0 + 1);
    y1 = y1.min(h).max(y0 + 1);
    Some((x0 as i32, y0 as i32, x1 as i32, y1 as i32))
}

/// 居中最大 4:1 裁剪框。复刻 media_codec.default_4to1_crop_box
/// （含 Python 的 round-half-even：宽度为 4k+2 时向偶数取整）。
pub fn default_4to1_crop_box(width: u32, height: u32) -> CropBox {
    if width == 0 || height == 0 {
        return (0, 0, 1, 1);
    }
    let w = width as i64;
    let h = height as i64;
    let (cw, ch) = if w >= h * 4 {
        (h * 4, h)
    } else {
        let r = (width as f64 / 4.0).round_ties_even() as i64;
        (w, h.min(r.max(1)).max(1))
    };
    let x0 = (w - cw) / 2;
    let y0 = (h - ch) / 2;
    (x0 as i32, y0 as i32, (x0 + cw) as i32, (y0 + ch) as i32)
}

/// 缩放适配模式。Python 端用 "contain" 字符串，其它值一律按 "cover" 处理。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FitMode {
    Cover,
    Contain,
}

impl Default for FitMode {
    fn default() -> Self {
        FitMode::Cover
    }
}

impl FitMode {
    /// 宽松解析：忽略大小写与首尾空白，只有 "contain" 是 Contain，其余一律 Cover
    /// （与 Python 的 fit_mode != "contain" 即 cover 一致）。
    pub fn from_mode_str(s: &str) -> Self {
        if s.trim().eq_ignore_ascii_case("contain") {
            FitMode::Contain
        } else {
            FitMode::Cover
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            FitMode::Cover => "cover",
            FitMode::Contain => "contain",
        }
    }
}

impl From<&str> for FitMode {
    fn from(s: &str) -> Self {
        FitMode::from_mode_str(s)
    }
}

impl From<String> for FitMode {
    fn from(s: String) -> Self {
        FitMode::from_mode_str(&s)
    }
}

impl std::str::FromStr for FitMode {
    type Err = std::convert::Infallible;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(FitMode::from_mode_str(s))
    }
}

impl std::fmt::Display for FitMode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 图片转换选项。默认值与 Python media_codec.convert_media_file 的参数默认值一致。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ConvertOptions {
    /// 空字符串 => 用文件名（去扩展名，取前 8 个字符）作为标签。
    pub label: String,
    pub loop_count: u16,
    pub threshold: u8,
    pub dither: bool,
    pub invert: bool,
    pub fit_mode: FitMode,
    pub speed_scale: f64,
    pub max_frames: usize,
    pub crop_box: Option<CropBox>,
}

impl Default for ConvertOptions {
    fn default() -> Self {
        ConvertOptions {
            label: String::new(),
            loop_count: 0,
            threshold: 128,
            dither: false,
            invert: false,
            fit_mode: FitMode::Cover,
            speed_scale: 1.0,
            max_frames: MEDIA_MAX_FRAMES,
            crop_box: None,
        }
    }
}

impl ConvertOptions {
    pub fn new() -> Self {
        Self::default()
    }
}

/// render_rgba_to_frame512 也接受 ConvertOptions（只用其中的渲染字段）。
pub type RenderOptions = ConvertOptions;

/// 供裁剪弹窗使用的源图信息：首帧 RGBA + 原始尺寸 + 动画信息。
#[derive(Debug, Clone)]
pub struct SourceImage {
    pub rgba: RgbaImage,
    pub width: u32,
    pub height: u32,
    pub is_animated: bool,
    pub frame_count: usize,
}

/// 解码后的图片序列（帧已经是 Pillow 语义下的完整 RGBA 画面）。
struct DecodedSequence {
    width: u32,
    height: u32,
    frames: Vec<RgbaImage>,
    delays_ms: Vec<u32>,
    is_animated: bool,
    /// 当 limit 截断时可能小于真实帧数（仅 load_source_image 用 usize::MAX 取精确值）。
    frame_count: usize,
}

const LANCZOS_PRECISION_BITS: i32 = 22;
const LANCZOS_ROUND: i32 = 1 << (LANCZOS_PRECISION_BITS - 1);
const LANCZOS_FIXED_SCALE: f64 = (1u32 << 22) as f64;

fn sinc_filter(mut x: f64) -> f64 {
    if x == 0.0 {
        return 1.0;
    }
    x *= std::f64::consts::PI;
    x.sin() / x
}

fn lanczos_filter(x: f64) -> f64 {
    if (-3.0..3.0).contains(&x) {
        sinc_filter(x) * sinc_filter(x / 3.0)
    } else {
        0.0
    }
}

struct ResampleCoeffs {
    starts: Vec<usize>,
    counts: Vec<usize>,
    /// out_size * ksize 个 22 位定点系数。
    k: Vec<i32>,
    ksize: usize,
}

/// 复刻 Pillow precompute_coeffs + normalize_coeffs_8bpc（1D，全图 box）。
fn precompute_coeffs(in_size: usize, out_size: usize) -> ResampleCoeffs {
    let scale = in_size as f64 / out_size as f64;
    let filterscale = if scale < 1.0 { 1.0 } else { scale };
    let support = 3.0 * filterscale;
    let ksize = (support.ceil() as usize) * 2 + 1;
    let inv_filterscale = 1.0 / filterscale;

    let mut kk = vec![0.0f64; out_size * ksize];
    let mut starts = Vec::with_capacity(out_size);
    let mut counts = Vec::with_capacity(out_size);

    for xx in 0..out_size {
        let center = (xx as f64 + 0.5) * scale;
        let mut xmin = (center - support + 0.5) as i32;
        if xmin < 0 {
            xmin = 0;
        }
        let mut xmax = (center + support + 0.5) as i32;
        if xmax > in_size as i32 {
            xmax = in_size as i32;
        }
        let count = (xmax - xmin).max(0) as usize;
        let base = xx * ksize;
        let mut ww = 0.0f64;
        for x in 0..count {
            let w = lanczos_filter((x as f64 + xmin as f64 - center + 0.5) * inv_filterscale);
            kk[base + x] = w;
            ww += w;
        }
        if ww != 0.0 {
            for x in 0..count {
                kk[base + x] /= ww;
            }
        }
        // 剩余槽位保持 0.0（与 Pillow 的 k[x] = 0 一致）。
        starts.push(xmin as usize);
        counts.push(count);
    }

    let mut k = vec![0i32; out_size * ksize];
    for i in 0..out_size * ksize {
        let v = kk[i];
        k[i] = if v < 0.0 {
            (-0.5 + v * LANCZOS_FIXED_SCALE) as i32
        } else {
            (0.5 + v * LANCZOS_FIXED_SCALE) as i32
        };
    }
    ResampleCoeffs {
        starts,
        counts,
        k,
        ksize,
    }
}

#[inline]
fn clip8_resample(v: i32) -> u8 {
    // Pillow 的 _clip8_lookups 等价于 clamp(v >> 22, 0, 255)（已用参考表验证）。
    (v >> LANCZOS_PRECISION_BITS).clamp(0, 255) as u8
}

fn resample_horizontal(
    src: &[u8],
    src_w: usize,
    y_first: usize,
    y_count: usize,
    dst_w: usize,
    c: &ResampleCoeffs,
) -> Vec<u8> {
    let mut out = vec![0u8; dst_w * y_count];
    for oy in 0..y_count {
        let row = (y_first + oy) * src_w;
        let line = &src[row..row + src_w];
        let out_row = oy * dst_w;
        for xx in 0..dst_w {
            let start = c.starts[xx];
            let count = c.counts[xx];
            let kb = &c.k[xx * c.ksize..xx * c.ksize + count];
            let mut ss = LANCZOS_ROUND;
            for x in 0..count {
                ss += line[start + x] as i32 * kb[x];
            }
            out[out_row + xx] = clip8_resample(ss);
        }
    }
    out
}

fn resample_vertical(
    src: &[u8],
    xsize: usize,
    y_shift: usize,
    dst_h: usize,
    c: &ResampleCoeffs,
) -> Vec<u8> {
    let mut out = vec![0u8; xsize * dst_h];
    for yy in 0..dst_h {
        let start = c.starts[yy] - y_shift;
        let count = c.counts[yy];
        let kb = &c.k[yy * c.ksize..yy * c.ksize + count];
        let out_row = yy * xsize;
        for xx in 0..xsize {
            let mut ss = LANCZOS_ROUND;
            for y in 0..count {
                ss += src[(start + y) * xsize + xx] as i32 * kb[y];
            }
            out[out_row + xx] = clip8_resample(ss);
        }
    }
    out
}

/// 单通道 8bpc 的 Lanczos 缩放（Pillow Image.resize(..., LANCZOS) 的定点复刻）。
fn lanczos_resize(src: &[u8], src_w: usize, src_h: usize, dst_w: usize, dst_h: usize) -> Vec<u8> {
    if dst_w == src_w && dst_h == src_h {
        return src.to_vec();
    }
    let vert = precompute_coeffs(src_h, dst_h);
    let ybox_first = vert.starts[0];
    let ybox_last = vert.starts[dst_h - 1] + vert.counts[dst_h - 1];
    let need_h = dst_w != src_w;
    let need_v = dst_h != src_h;

    if need_h {
        let horiz = precompute_coeffs(src_w, dst_w);
        let temp = resample_horizontal(
            src,
            src_w,
            ybox_first,
            ybox_last - ybox_first,
            dst_w,
            &horiz,
        );
        if need_v {
            resample_vertical(&temp, dst_w, ybox_first, dst_h, &vert)
        } else {
            temp
        }
    } else if need_v {
        resample_vertical(src, src_w, 0, dst_h, &vert)
    } else {
        src.to_vec()
    }
}

/// RGBA -> L 的 Pillow 定点公式（忽略 alpha）。
fn rgba_to_luma(rgba: &RgbaImage) -> Vec<u8> {
    let raw = rgba.as_raw();
    let mut out = Vec::with_capacity(raw.len() / 4);
    for p in raw.chunks_exact(4) {
        let l = (p[0] as u32 * 19595 + p[1] as u32 * 38470 + p[2] as u32 * 7471 + 0x8000) >> 16;
        out.push(l as u8);
    }
    out
}

#[inline]
fn clip8_dither(v: i32) -> i32 {
    if v <= 0 {
        0
    } else if v < 256 {
        v
    } else {
        255
    }
}

/// Pillow Convert.c tobilevel 的 L -> 1 Floyd-Steinberg 整数误差扩散。
/// 返回 128x32 个 0/1 像素（1 = 白）。
fn dither_floyd_steinberg(luma: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut errors = vec![0i32; w + 1];
    let mut out = vec![0u8; w * h];
    for y in 0..h {
        let mut l = 0i32;
        let mut l0 = 0i32;
        let mut l1 = 0i32;
        for x in 0..w {
            l = clip8_dither(luma[y * w + x] as i32 + (l + errors[x + 1]) / 16);
            let white = if l > 128 { 255i32 } else { 0i32 };
            out[y * w + x] = if white != 0 { 1 } else { 0 };
            l -= white;
            let l2 = l;
            let d2 = l + l;
            l += d2;
            errors[x] = l + l0;
            l += d2;
            l0 = l + l1;
            l1 = l2;
            l += d2;
        }
        errors[w] = l0;
    }
    out
}

/// 将单帧 RGBA 图片经裁剪、Lanczos 缩放、反色、阈值/Floyd-Steinberg 抖动
/// 转为 512 字节 SSD1306 页格式帧。只使用 options 的 crop_box/threshold/dither/
/// invert/fit_mode 字段（其余字段忽略）。
pub fn render_rgba_to_frame512(rgba_img: &RgbaImage, options: &ConvertOptions) -> Vec<u8> {
    let (w, h) = rgba_img.dimensions();
    if w == 0 || h == 0 {
        return vec![0u8; MEDIA_FRAME_BYTES];
    }
    let boxed = clamp_crop_box(options.crop_box, w, h);
    let owned: Option<RgbaImage> = match boxed {
        Some(b) if b != (0, 0, w as i32, h as i32) => Some(
            image::imageops::crop_imm(
                rgba_img,
                b.0 as u32,
                b.1 as u32,
                (b.2 - b.0) as u32,
                (b.3 - b.1) as u32,
            )
            .to_image(),
        ),
        _ => None,
    };
    let cur: &RgbaImage = owned.as_ref().unwrap_or(rgba_img);
    let gw = cur.width() as usize;
    let gh = cur.height() as usize;
    let gray = rgba_to_luma(cur);

    let mut target: Vec<u8>;
    if options.fit_mode == FitMode::Contain {
        let scale = (128.0 / gw as f64).min(32.0 / gh as f64);
        let nw = ((gw as f64 * scale).round_ties_even() as i64).max(1) as usize;
        let nh = ((gh as f64 * scale).round_ties_even() as i64).max(1) as usize;
        let resized = lanczos_resize(&gray, gw, gh, nw, nh);
        target = vec![0u8; MEDIA_FRAME_WIDTH * MEDIA_FRAME_HEIGHT];
        let dx = (128i64 - nw as i64) / 2;
        let dy = (32i64 - nh as i64) / 2;
        for y in 0..nh {
            let ty = dy + y as i64;
            if ty < 0 || ty >= MEDIA_FRAME_HEIGHT as i64 {
                continue;
            }
            for x in 0..nw {
                let tx = dx + x as i64;
                if tx < 0 || tx >= MEDIA_FRAME_WIDTH as i64 {
                    continue;
                }
                target[(ty as usize) * MEDIA_FRAME_WIDTH + tx as usize] = resized[y * nw + x];
            }
        }
    } else {
        let scale = (128.0 / gw as f64).max(32.0 / gh as f64);
        let nw = ((gw as f64 * scale).round_ties_even() as i64).max(1) as usize;
        let nh = ((gh as f64 * scale).round_ties_even() as i64).max(1) as usize;
        let resized = lanczos_resize(&gray, gw, gh, nw, nh);
        let left = (nw as i64 - 128) / 2;
        let top = (nh as i64 - 32) / 2;
        target = vec![0u8; MEDIA_FRAME_WIDTH * MEDIA_FRAME_HEIGHT];
        for y in 0..MEDIA_FRAME_HEIGHT {
            let sy = top + y as i64;
            if sy < 0 || sy >= nh as i64 {
                continue;
            }
            for x in 0..MEDIA_FRAME_WIDTH {
                let sx = left + x as i64;
                if sx < 0 || sx >= nw as i64 {
                    continue;
                }
                target[y * MEDIA_FRAME_WIDTH + x] = resized[sy as usize * nw + sx as usize];
            }
        }
    }

    if options.invert {
        for v in target.iter_mut() {
            *v = 255 - *v;
        }
    }

    let mono: Vec<u8> = if options.dither {
        dither_floyd_steinberg(&target, MEDIA_FRAME_WIDTH, MEDIA_FRAME_HEIGHT)
    } else {
        target
            .iter()
            .map(|&v| if v >= options.threshold { 1u8 } else { 0u8 })
            .collect()
    };
    pack_ssd1306_page_frame(&mono)
}

#[derive(Clone, Copy)]
struct Rect {
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
}

enum PendingDispose {
    Fill { rect: Rect, rgba: [u8; 4] },
    Restore { rect: Rect, pixels: Vec<u8> },
}

fn palette_rgb(palette: Option<&[u8]>, idx: u8) -> [u8; 3] {
    match palette {
        Some(p) => {
            let i = idx as usize * 3;
            if i + 3 <= p.len() {
                [p[i], p[i + 1], p[i + 2]]
            } else if p.len() >= 3 {
                [p[0], p[1], p[2]]
            } else {
                [idx, idx, idx]
            }
        }
        None => [idx, idx, idx],
    }
}

fn crop_rect(canvas: &[u8], w: usize, rect: Rect) -> Vec<u8> {
    let rw = rect.x1 - rect.x0;
    let rh = rect.y1 - rect.y0;
    let mut out = Vec::with_capacity(rw * rh * 4);
    for y in rect.y0..rect.y1 {
        let start = (y * w + rect.x0) * 4;
        out.extend_from_slice(&canvas[start..start + rw * 4]);
    }
    out
}

fn apply_dispose(canvas: &mut [u8], w: usize, pending: PendingDispose) {
    match pending {
        PendingDispose::Fill { rect, rgba } => {
            for y in rect.y0..rect.y1 {
                for x in rect.x0..rect.x1 {
                    let d = (y * w + x) * 4;
                    canvas[d..d + 4].copy_from_slice(&rgba);
                }
            }
        }
        PendingDispose::Restore { rect, pixels } => {
            let rw = rect.x1 - rect.x0;
            for (i, y) in (rect.y0..rect.y1).enumerate() {
                let d = (y * w + rect.x0) * 4;
                canvas[d..d + rw * 4].copy_from_slice(&pixels[i * rw * 4..(i + 1) * rw * 4]);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_gif_frame(
    canvas: &mut [u8],
    w: usize,
    h: usize,
    left: usize,
    top: usize,
    fw: usize,
    fh: usize,
    buf: &[u8],
    skip_transparent: bool,
) {
    for fy in 0..fh {
        let cy = top + fy;
        if cy >= h {
            continue;
        }
        for fx in 0..fw {
            let cx = left + fx;
            if cx >= w {
                continue;
            }
            let s = (fy * fw + fx) * 4;
            if skip_transparent && buf[s + 3] == 0 {
                continue;
            }
            let d = (cy * w + cx) * 4;
            canvas[d..d + 4].copy_from_slice(&buf[s..s + 4]);
        }
    }
}

struct GifFrame {
    delay: u16,
    dispose: u8,
    transparent: Option<u8>,
    left: usize,
    top: usize,
    width: usize,
    height: usize,
    palette: Vec<u8>,
    buffer: Vec<u8>,
}

/// 用 gif crate 解码，并复刻 Pillow GifImagePlugin 的 disposal/transparency 合成。
fn decode_gif(bytes: &[u8], limit: usize) -> Result<DecodedSequence, MediaError> {
    let mut opts = gif::DecodeOptions::new();
    opts.set_color_output(gif::ColorOutput::RGBA);
    let mut decoder = opts
        .read_info(Cursor::new(bytes))
        .map_err(|e| MediaError::Image(e.to_string()))?;
    let w = decoder.width() as usize;
    let h = decoder.height() as usize;
    if w == 0 || h == 0 {
        return Err(MediaError::Image("GIF 尺寸为 0".to_string()));
    }
    let global_palette = decoder.global_palette().map(|p| p.to_vec());
    let bg_index = decoder.bg_color().unwrap_or(0).min(255) as u8;

    let mut canvas = vec![0u8; w * h * 4];
    let mut started = false;
    let mut mode_rgba = false;
    let mut disposal_method: u8 = 0;
    let mut pending: Option<PendingDispose> = None;
    let mut count = 0usize;
    let mut frames: Vec<RgbaImage> = Vec::new();
    let mut delays: Vec<u32> = Vec::new();

    loop {
        let meta = {
            let frame = match decoder
                .read_next_frame()
                .map_err(|e| MediaError::Image(e.to_string()))?
            {
                Some(f) => f,
                None => break,
            };
            let fw = frame.width as usize;
            let fh = frame.height as usize;
            let buffered = frame.buffer.to_vec();
            if buffered.len() < fw * fh * 4 {
                return Err(MediaError::Image("GIF 帧数据长度异常".to_string()));
            }
            GifFrame {
                delay: frame.delay,
                dispose: frame.dispose as u8,
                transparent: frame.transparent,
                left: frame.left as usize,
                top: frame.top as usize,
                width: fw,
                height: fh,
                palette: frame
                    .palette
                    .clone()
                    .or_else(|| global_palette.clone())
                    .unwrap_or_default(),
                buffer: buffered,
            }
        };
        if meta.dispose != 0 {
            disposal_method = meta.dispose;
        }
        let palette: Option<&[u8]> = if meta.palette.is_empty() {
            None
        } else {
            Some(&meta.palette)
        };
        let rect = Rect {
            x0: meta.left.min(w),
            y0: meta.top.min(h),
            x1: (meta.left + meta.width).min(w),
            y1: (meta.top + meta.height).min(h),
        };

        if !started {
            // 第 0 帧：P 画布初始填充为 transparent 索引（无透明则索引 0）。
            let fill_idx = meta.transparent.unwrap_or(0);
            let rgb = palette_rgb(palette, fill_idx);
            let alpha = if meta.transparent.is_some() {
                0u8
            } else {
                255u8
            };
            for p in canvas.chunks_exact_mut(4) {
                p[0] = rgb[0];
                p[1] = rgb[1];
                p[2] = rgb[2];
                p[3] = alpha;
            }
            draw_gif_frame(
                &mut canvas,
                w,
                h,
                meta.left,
                meta.top,
                meta.width,
                meta.height,
                &meta.buffer,
                false,
            );
            started = true;
            mode_rgba = meta.transparent.is_some();
            pending = match disposal_method {
                2 => {
                    let idx = meta.transparent.unwrap_or(bg_index);
                    let rgb = palette_rgb(palette, idx);
                    let a = if meta.transparent.is_some() { 0 } else { 255 };
                    Some(PendingDispose::Fill {
                        rect,
                        rgba: [rgb[0], rgb[1], rgb[2], a],
                    })
                }
                3 => match meta.transparent {
                    Some(t) => {
                        let rgb = palette_rgb(palette, t);
                        Some(PendingDispose::Fill {
                            rect,
                            rgba: [rgb[0], rgb[1], rgb[2], 0],
                        })
                    }
                    None => None,
                },
                _ => None,
            };
        } else {
            if let Some(p) = pending.take() {
                apply_dispose(&mut canvas, w, p);
            }
            pending = match disposal_method {
                2 => match meta.transparent {
                    Some(t) => {
                        let rgb = palette_rgb(palette, t);
                        Some(PendingDispose::Fill {
                            rect,
                            rgba: [rgb[0], rgb[1], rgb[2], if mode_rgba { 0 } else { 255 }],
                        })
                    }
                    None => {
                        let rgb = palette_rgb(palette, bg_index);
                        Some(PendingDispose::Fill {
                            rect,
                            rgba: [rgb[0], rgb[1], rgb[2], 255],
                        })
                    }
                },
                3 => Some(PendingDispose::Restore {
                    rect,
                    pixels: crop_rect(&canvas, w, rect),
                }),
                _ => None,
            };
            draw_gif_frame(
                &mut canvas,
                w,
                h,
                meta.left,
                meta.top,
                meta.width,
                meta.height,
                &meta.buffer,
                true,
            );
        }

        count += 1;
        if count <= limit {
            frames.push(
                RgbaImage::from_raw(w as u32, h as u32, canvas.clone())
                    .expect("GIF canvas size is valid"),
            );
            delays.push(if meta.delay == 0 {
                100
            } else {
                meta.delay as u32 * 10
            });
        }
        // limit == 1 且还不知道是否动画时，再看一帧以确定 is_animated。
        if count >= limit && (count >= 2 || limit == 0) {
            break;
        }
    }

    if count == 0 {
        return Err(MediaError::Image("GIF 不包含任何帧".to_string()));
    }
    Ok(DecodedSequence {
        width: w as u32,
        height: h as u32,
        frames,
        delays_ms: delays,
        is_animated: count > 1,
        frame_count: count,
    })
}

/// WebP：静态走 image::load_from_memory，动画走 image 的 AnimationDecoder
/// （image-webp 自己完成帧合成）；之后与 GIF 一样再做 alpha_composite 累加。
fn decode_webp(bytes: &[u8], limit: usize) -> Result<DecodedSequence, MediaError> {
    let dec = image::codecs::webp::WebPDecoder::new(Cursor::new(bytes))
        .map_err(|e| MediaError::Image(e.to_string()))?;
    if !dec.has_animation() {
        let img = image::load_from_memory_with_format(bytes, ImageFormat::WebP)
            .map_err(MediaError::from)?
            .to_rgba8();
        let (w, h) = img.dimensions();
        let mut frames = Vec::new();
        let mut delays = Vec::new();
        if limit >= 1 {
            frames.push(img);
            delays.push(100);
        }
        return Ok(DecodedSequence {
            width: w,
            height: h,
            frames,
            delays_ms: delays,
            is_animated: false,
            frame_count: 1,
        });
    }
    let (w, h) = dec.dimensions();
    let mut frames = Vec::new();
    let mut delays = Vec::new();
    let mut count = 0usize;
    for item in dec.into_frames() {
        let frame = item.map_err(MediaError::from)?;
        let (num, den) = frame.delay().numer_denom_ms();
        let ms = if den == 0 { 0 } else { num / den };
        let raw_delay = if ms == 0 { 100 } else { ms };
        count += 1;
        if count <= limit {
            frames.push(frame.into_buffer());
            delays.push(raw_delay);
        }
        if count >= limit {
            break;
        }
    }
    Ok(DecodedSequence {
        width: w,
        height: h,
        frames,
        delays_ms: delays,
        is_animated: true,
        frame_count: count,
    })
}

fn decode_sequence(path: &Path, limit: usize) -> Result<DecodedSequence, MediaError> {
    let bytes =
        std::fs::read(path).map_err(|e| MediaError::Io(format!("{}: {}", path.display(), e)))?;
    let format = image::guess_format(&bytes).map_err(|e| MediaError::Image(e.to_string()))?;
    match format {
        ImageFormat::Gif => decode_gif(&bytes, limit),
        ImageFormat::WebP => decode_webp(&bytes, limit),
        fmt => {
            let img = image::load_from_memory_with_format(&bytes, fmt).map_err(MediaError::from)?;
            let rgba = img.to_rgba8();
            let (w, h) = rgba.dimensions();
            let mut frames = Vec::new();
            let mut delays = Vec::new();
            if limit >= 1 {
                frames.push(rgba);
                delays.push(100);
            }
            Ok(DecodedSequence {
                width: w,
                height: h,
                frames,
                delays_ms: delays,
                is_animated: false,
                frame_count: 1,
            })
        }
    }
}

/// Pillow ImagingAlphaComposite（RGBA，7 位精度定点）的精确移植。
fn alpha_composite_rgba(dst: &RgbaImage, src: &RgbaImage) -> RgbaImage {
    debug_assert_eq!(dst.dimensions(), src.dimensions());
    let (w, h) = dst.dimensions();
    let mut out = RgbaImage::new(w, h);
    {
        let d = dst.as_raw();
        let s = src.as_raw();
        let o = out.as_mut();
        for i in 0..(w as usize * h as usize) {
            let j = i * 4;
            if s[j + 3] == 0 {
                o[j..j + 4].copy_from_slice(&d[j..j + 4]);
                continue;
            }
            let blend = d[j + 3] as u32 * (255 - s[j + 3] as u32);
            let outa255 = s[j + 3] as u32 * 255 + blend;
            let coef1 = s[j + 3] as u32 * 255 * 255 * (1 << 7) / outa255;
            let coef2 = 255 * (1 << 7) - coef1;
            for c in 0..3 {
                let tmp = s[j + c] as u32 * coef1 + d[j + c] as u32 * coef2;
                let x = tmp + (0x80 << 7);
                let div = ((x >> 8) + x) >> 8;
                o[j + c] = (div >> 7) as u8;
            }
            let x = outa255 + 0x80;
            o[j + 3] = (((x >> 8) + x) >> 8) as u8;
        }
    }
    out
}

/// 读取图片/GIF 首帧 RGBA 与元信息（供裁剪弹窗使用）。
pub fn load_source_image<P: AsRef<Path>>(path: P) -> Result<SourceImage, MediaError> {
    let seq = decode_sequence(path.as_ref(), usize::MAX)?;
    let frame_count = seq.frame_count;
    let is_animated = seq.is_animated && frame_count > 1;
    let width = seq.width;
    let height = seq.height;
    let first = seq
        .frames
        .into_iter()
        .next()
        .ok_or_else(|| MediaError::Image("图片不包含任何帧".to_string()))?;
    Ok(SourceImage {
        rgba: first,
        width,
        height,
        is_animated,
        frame_count,
    })
}

/// 将 PNG/JPG/BMP/GIF/WebP 转换为 MED1 资源包。逐字节复刻
/// media_codec.convert_media_file（含动画累加、延时缩放、帧数上限、标签回退）。
pub fn convert_media_file<P: AsRef<Path>>(
    path: P,
    options: &ConvertOptions,
) -> Result<EncodedAsset, MediaError> {
    let path = path.as_ref();
    let seq = decode_sequence(path, options.max_frames)?;
    let is_anim = seq.is_animated;
    let (w, h) = (seq.width, seq.height);
    let speed = options.speed_scale.min(4.0).max(0.25);

    let mut canvas: Option<RgbaImage> = None;
    let mut frames: Vec<(Vec<u8>, u32)> = Vec::with_capacity(seq.frames.len());

    for i in 0..seq.frames.len() {
        let rgba = &seq.frames[i];
        let raw_delay = seq.delays_ms.get(i).copied().unwrap_or(100);
        let delay = (raw_delay as f64 / speed).round_ties_even().max(15.0) as u32;
        let frame512 = if is_anim {
            let base = canvas
                .get_or_insert_with(|| RgbaImage::from_pixel(w, h, image::Rgba([0, 0, 0, 255])));
            let comp = alpha_composite_rgba(base, rgba);
            let f = render_rgba_to_frame512(&comp, options);
            canvas = Some(comp);
            f
        } else {
            render_rgba_to_frame512(rgba, options)
        };
        frames.push((frame512, delay));
    }

    let asset_type = if is_anim && frames.len() > 1 {
        MEDIA_ASSET_TYPE_GIF
    } else {
        MEDIA_ASSET_TYPE_IMAGE
    };

    let mut label = options.label.clone();
    if label.is_empty() {
        let file_name = path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let stem = Path::new(&file_name)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| file_name.clone());
        label = stem.chars().take(8).collect();
    }

    build_med1_asset(&frames, asset_type, &label, options.loop_count)
}

/// Python media_codec.render_text_frame("O1C") 生成的 512 字节 SSD1306 预览帧。
/// 生成环境：Pillow 12.3.0，consola.ttf 20（Windows），128x32 mode "1"。
pub static DEFAULT_O1C_FRAME: [u8; MEDIA_FRAME_BYTES] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 240, 252, 28, 6, 6, 6, 14, 252, 240, 0, 0, 0,
    24, 12, 4, 254, 254, 0, 0, 0, 0, 0, 224, 248, 28, 14, 6, 6, 6, 6, 12, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 7, 31, 56, 48, 48,
    48, 28, 31, 7, 0, 0, 0, 48, 48, 48, 63, 63, 48, 48, 48, 0, 0, 7, 15, 28, 56, 48, 48, 48, 48,
    24, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];

/// 模拟主界面 O1C 的默认 512 字节预览帧（与 Python render_text_frame("O1C") 逐字节相同）。
pub fn default_o1c_frame() -> &'static [u8; MEDIA_FRAME_BYTES] {
    &DEFAULT_O1C_FRAME
}
