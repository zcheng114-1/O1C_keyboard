//! Intel HEX 固件解析与安全校验（hex_firmware.py 的 Rust 移植）。
//!
//! 专用于 CH32V307WCU6 方案 C USB OTA 升级：
//!   * 逐行校验 Intel HEX 校验和
//!   * 兼容 0x00000000 与 0x08000000 两种起始地址映射（返回的 base_addr 一律是
//!     有效目标基址 FW_TARGET_BASE = 0x08000000，与 Python 一致）
//!   * 严格限制目标范围为 64 KB 应用区
//!   * 校验首字为有效 RISC-V JAL 入口 (opcode 0x6F)
//!   * 计算整包 IEEE CRC32（与固件 UserParam_Crc32 完全一致）
//!   * 扫描并校验 20 字节 O1C_OTA1 合法性标记（CRC32 + 版本 + 芯片代号 + 分区上限）

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const FW_TARGET_BASE: u32 = 0x0800_0000;
pub const FW_MAX_BYTES: usize = 65536;
pub const FW_MIN_BYTES: usize = 4096;
pub const FW_PAGE_SIZE: usize = 4096;
pub const FW_ALIGN_BYTES: usize = 256;

pub const OTA_MARKER_MAGIC: &[u8; 8] = b"O1C_OTA1";
pub const OTA_MARKER_SIZE: usize = 20;
pub const OTA_MARKER_CHIP_TAG: u16 = 0x0307;
pub const OTA_MARKER_MAX_KB: u16 = 64;

/// 固件解析错误。NotFound 对应 Python 的 FileNotFoundError；其它校验错误对应
/// ValueError（Invalid 的文本与 Python 的报错保持一致）。
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum FirmwareError {
    #[error("找不到固件文件：{0}")]
    NotFound(String),
    #[error("{0}")]
    Invalid(String),
}

/// 解析结果，字段与 Python hex_firmware.ParsedFirmware 一一对应。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedFirmware {
    /// 传入的路径（parse_intel_hex_str 时为空字符串）。
    pub path: String,
    /// 文件名（os.path.basename）。
    pub name: String,
    /// 有效目标基址，始终为 FW_TARGET_BASE (0x08000000)。
    pub base_addr: u32,
    /// HEX 中出现的最小绝对地址。
    pub raw_min_addr: u32,
    /// HEX 中出现的最大绝对地址 + 1（开区间）。
    pub raw_max_addr: u32,
    /// raw_max_addr - 原始地址区间基址（0 或 0x08000000）。
    pub raw_bytes: usize,
    /// 填充后的固件镜像：长度至少 4096，按 256 对齐，空白填 0xFF，最多 64 KB。
    pub data: Vec<u8>,
    pub pages: usize,
    /// 整包 IEEE CRC32（含 0xFF 填充）。
    pub crc32: u32,
    /// 前 4 字节小端读取的首字。
    pub first_word: u32,
    pub ota_ver: u16,
    pub ota_chip_tag: u16,
    pub ota_max_kb: u16,
}

const OTA_MARKER_MISSING: &str = "固件缺少有效的 O1C_OTA1 合法性标记！该文件可能是旧版固件、未包含 fw_update.c 或非本机固件，已禁止下发以防变砖/循环重启。";

/// 扫描并校验 20 字节 O1C_OTA1 合法性标记，返回 (ota_ver, chip_tag, max_kb)。
/// 逐字节复刻 hex_firmware.find_ota_marker：CRC 不匹配则从下一个字节继续找；
/// CRC 匹配但字段不合法则立即报错。
pub fn find_ota_marker(data: &[u8]) -> Result<(u16, u16, u16), FirmwareError> {
    let magic = OTA_MARKER_MAGIC.as_slice();
    let mut pos = 0usize;
    while pos + magic.len() <= data.len() {
        let mut found: Option<usize> = None;
        let mut i = pos;
        while i + magic.len() <= data.len() {
            if &data[i..i + magic.len()] == magic {
                found = Some(i);
                break;
            }
            i += 1;
        }
        let idx = match found {
            Some(v) => v,
            None => break,
        };
        if idx + OTA_MARKER_SIZE > data.len() {
            break;
        }
        let blob = &data[idx..idx + OTA_MARKER_SIZE];
        let ota_ver = u16::from_le_bytes([blob[8], blob[9]]);
        let chip_tag = u16::from_le_bytes([blob[10], blob[11]]);
        let max_kb = u16::from_le_bytes([blob[12], blob[13]]);
        let rx_crc = u32::from_le_bytes([blob[16], blob[17], blob[18], blob[19]]);
        let calc_crc = crc32fast::hash(&blob[..16]);
        if calc_crc == rx_crc {
            if ota_ver < 1 {
                return Err(FirmwareError::Invalid(format!(
                    "固件 OTA 标记版本无效：{ota_ver}"
                )));
            }
            if chip_tag != OTA_MARKER_CHIP_TAG {
                return Err(FirmwareError::Invalid(format!(
                    "芯片代号不匹配：0x{chip_tag:04X}（需要 0x{OTA_MARKER_CHIP_TAG:04X} CH32V307）"
                )));
            }
            if max_kb != OTA_MARKER_MAX_KB {
                return Err(FirmwareError::Invalid(format!(
                    "固件分区上限不匹配：{max_kb} KB（需要 {OTA_MARKER_MAX_KB} KB）"
                )));
            }
            return Ok((ota_ver, chip_tag, max_kb));
        }
        pos = idx + 1;
    }
    Err(FirmwareError::Invalid(OTA_MARKER_MISSING.to_string()))
}

fn err_line(lineno: usize, message: &str) -> FirmwareError {
    FirmwareError::Invalid(format!("第 {lineno} 行{message}"))
}

/// 解析 Intel HEX 文本（对应 Python 的逐行处理；路径/文件名留空）。
pub fn parse_intel_hex_str(text: &str) -> Result<ParsedFirmware, FirmwareError> {
    let mut ext_base: u64 = 0;
    let mut saw_eof = false;
    let mut mem: BTreeMap<u64, u8> = BTreeMap::new();

    // Python 的 open(..., "r") 使用 universal newlines：\r\n、\n、\r 都按换行处理。
    let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
    for (line_index, raw_line) in normalized.lines().enumerate() {
        let lineno = line_index + 1;
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if !line.starts_with(':') {
            return Err(err_line(lineno, "不是有效的 Intel HEX 记录（缺少 ':'）"));
        }
        let hex_str = &line[1..];
        if hex_str.chars().count() < 10 || hex_str.chars().count() % 2 != 0 {
            return Err(err_line(lineno, "长度异常"));
        }
        // Python bytes.fromhex 忽略 ASCII 空白；这里同样先过滤再按两位一字节解析。
        let mut filtered = String::with_capacity(hex_str.len());
        for c in hex_str.chars() {
            if matches!(c, ' ' | '\t' | '\n' | '\r' | '\x0b' | '\x0c') {
                continue;
            }
            if !c.is_ascii_hexdigit() {
                return Err(err_line(lineno, "包含非法十六进制字符"));
            }
            filtered.push(c);
        }
        if filtered.len() % 2 != 0 {
            return Err(err_line(lineno, "包含非法十六进制字符"));
        }
        let mut rec: Vec<u8> = Vec::with_capacity(filtered.len() / 2);
        let fb = filtered.as_bytes();
        let mut k = 0usize;
        while k < fb.len() {
            let hi = (fb[k] as char).to_digit(16).unwrap() as u8;
            let lo = (fb[k + 1] as char).to_digit(16).unwrap() as u8;
            rec.push((hi << 4) | lo);
            k += 2;
        }
        if rec.len() < 4 {
            return Err(err_line(lineno, "数据长度与声明不符"));
        }
        let byte_cnt = rec[0] as usize;
        let addr16 = ((rec[1] as u16) << 8) | rec[2] as u16;
        let rec_type = rec[3];
        if rec.len() != byte_cnt + 5 {
            return Err(err_line(lineno, "数据长度与声明不符"));
        }
        if rec.iter().map(|&b| b as u32).sum::<u32>() & 0xFF != 0 {
            return Err(err_line(lineno, "校验和错误"));
        }
        let data = &rec[4..4 + byte_cnt];
        match rec_type {
            0x00 => {
                let abs_addr = ext_base + addr16 as u64;
                for (i, b) in data.iter().enumerate() {
                    mem.insert(abs_addr + i as u64, *b);
                }
            }
            0x01 => {
                saw_eof = true;
                break;
            }
            0x02 => {
                if byte_cnt != 2 {
                    return Err(err_line(lineno, "扩展段地址记录长度错误"));
                }
                ext_base = (((data[0] as u64) << 8) | data[1] as u64) << 4;
            }
            0x04 => {
                if byte_cnt != 2 {
                    return Err(err_line(lineno, "扩展线性地址记录长度错误"));
                }
                ext_base = (((data[0] as u64) << 8) | data[1] as u64) << 16;
            }
            0x03 | 0x05 => {
                // Start segment/linear address record -- ignored safely.
                continue;
            }
            other => {
                return Err(err_line(
                    lineno,
                    &format!("存在不支持的记录类型 0x{other:02X}"),
                ));
            }
        }
    }

    if !saw_eof {
        return Err(FirmwareError::Invalid(
            "HEX 文件缺少 EOF 结束记录 (:00000001FF)".to_string(),
        ));
    }
    if mem.is_empty() {
        return Err(FirmwareError::Invalid(
            "HEX 文件不包含任何固件数据".to_string(),
        ));
    }

    let min_addr = *mem.keys().next().unwrap();
    let max_addr = *mem.keys().next_back().unwrap() + 1; // exclusive

    let base_addr: u64 = if min_addr >= 0x0800_0000 && max_addr <= 0x0800_0000 + FW_MAX_BYTES as u64
    {
        0x0800_0000
    } else if max_addr <= FW_MAX_BYTES as u64 {
        0
    } else {
        return Err(FirmwareError::Invalid(format!(
                "地址越界：0x{min_addr:08X}..0x{:08X} （仅允许 0x00000000..0x0000FFFF 或 0x08000000..0x0800FFFF 的 64 KB 应用区）",
                max_addr - 1
            )));
    };

    let rel_end = max_addr - base_addr;
    if rel_end > FW_MAX_BYTES as u64 {
        return Err(FirmwareError::Invalid(format!(
            "固件体积 {rel_end} B 超过 64 KB 应用区上限"
        )));
    }

    // 按 256 B 对齐，且至少 4 KB；空白区域填充 0xFF。
    let mut padded_len = FW_MIN_BYTES
        .max((((rel_end as usize) + FW_ALIGN_BYTES - 1) / FW_ALIGN_BYTES) * FW_ALIGN_BYTES);
    if padded_len > FW_MAX_BYTES {
        padded_len = FW_MAX_BYTES;
    }

    let mut img = vec![0xFFu8; padded_len];
    for (addr, val) in &mem {
        let off = *addr - base_addr;
        if off < padded_len as u64 {
            img[off as usize] = *val;
        }
    }

    let first_word = u32::from_le_bytes([img[0], img[1], img[2], img[3]]);
    if (first_word & 0x7F) != 0x6F {
        return Err(FirmwareError::Invalid(format!(
            "首字 0x{first_word:08X} 不是有效的 RISC-V JAL 入口指令 (opcode 0x6F)，请确认这是 CH32V307 应用固件"
        )));
    }

    let (ota_ver, ota_chip_tag, ota_max_kb) = find_ota_marker(&img)?;
    let crc32 = crc32fast::hash(&img);
    let pages = (padded_len + FW_PAGE_SIZE - 1) / FW_PAGE_SIZE;

    Ok(ParsedFirmware {
        path: String::new(),
        name: String::new(),
        base_addr: FW_TARGET_BASE,
        raw_min_addr: min_addr as u32,
        raw_max_addr: max_addr as u32,
        raw_bytes: rel_end as usize,
        data: img,
        pages,
        crc32,
        first_word,
        ota_ver,
        ota_chip_tag,
        ota_max_kb,
    })
}

/// 按 Python 的 open(..., encoding="utf-8", errors="ignore") 语义解码字节。
fn decode_utf8_ignore(bytes: &[u8]) -> String {
    match std::str::from_utf8(bytes) {
        Ok(s) => s.to_string(),
        Err(_) => {
            let mut out = String::new();
            let mut rest = bytes;
            loop {
                match std::str::from_utf8(rest) {
                    Ok(s) => {
                        out.push_str(s);
                        break;
                    }
                    Err(e) => {
                        let valid = e.valid_up_to();
                        // SAFETY: the prefix is reported as valid UTF-8.
                        out.push_str(unsafe { std::str::from_utf8_unchecked(&rest[..valid]) });
                        let skip = e.error_len().unwrap_or(rest.len() - valid);
                        if valid + skip >= rest.len() {
                            break;
                        }
                        rest = &rest[valid + skip..];
                    }
                }
            }
            out
        }
    }
}

/// 读取并解析 Intel HEX 固件文件（对应 hex_firmware.parse_intel_hex）。
/// 路径不存在或不是文件时返回 NotFound（等价 Python 的 FileNotFoundError）。
pub fn parse_intel_hex<P: AsRef<Path>>(path: P) -> Result<ParsedFirmware, FirmwareError> {
    let p = path.as_ref();
    if !p.is_file() {
        return Err(FirmwareError::NotFound(p.to_string_lossy().into_owned()));
    }
    let raw =
        std::fs::read(p).map_err(|e| FirmwareError::Invalid(format!("无法读取固件文件：{e}")))?;
    let text = decode_utf8_ignore(&raw);
    let mut fw = parse_intel_hex_str(&text)?;
    fw.path = p.to_string_lossy().into_owned();
    fw.name = p
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    Ok(fw)
}
