//! Pure Rust port of the host-side, wire-level parts of vendor_hid_protocol.py.
//!
//! This module has no hidapi or GUI dependency: it only builds and parses
//! frames. Device enumeration / reading / writing belongs to the platform
//! layer. Every builder emits the exact byte sequence of the Python
//! reference and every parser follows its version-dependent field rules.
//!
//! Numeric arguments use the natural wire width (u8 / u16 / u32). Rust
//! callers therefore validate or cast at the boundary instead of relying on
//! Python's implicit "& 0xFF" truncation. Ordering, validity checks and
//! error strings for the fallible builders mirror the Python functions.

use serde::{Deserialize, Serialize};
use thiserror::Error;

// ---------------------------------------------------------------------------
// Device identity / report geometry
// ---------------------------------------------------------------------------

pub const DEFAULT_VID: u16 = 0x0483;
pub const DEFAULT_PID: u16 = 0x0381;
pub const DEFAULT_USAGE_PAGE: u16 = 0xFF00;
pub const DEFAULT_USAGE: u16 = 0x0001;

pub const VND_IN_MAGIC: [u8; 2] = [0x4F, 0x55];
pub const VND_IN_FMT_VER_MIN: u8 = 0x01;
pub const VND_IN_FMT_VER_MAX: u8 = 0x06;
pub const VND_IN_REPORT_LEN: usize = 64;
pub const VND_OUT_REPORT_LEN: usize = 64;

// ---------------------------------------------------------------------------
// MD 64 byte extension frame (parallel to 4F 55 telemetry and AA 55 control)
// ---------------------------------------------------------------------------

pub const MD_MAGIC: [u8; 2] = [0x4D, 0x44];
pub const MD_PROTO_VERSION: u8 = 0x01;
pub const MD_HDR_LEN: usize = 16;
pub const MD_MAX_PAYLOAD_LEN: usize = 48;
pub const MD_OUT_REPORT_LEN: usize = VND_OUT_REPORT_LEN;

pub const MD_TYPE_PING: u8 = 0x01;
pub const MD_TYPE_STREAM_CTRL: u8 = 0x02;
pub const MD_TYPE_ECHO: u8 = 0x03;
pub const MD_TYPE_GET_KEYMAP: u8 = 0x04;

pub const MD_TYPE_START_STORE: u8 = 0x10;
pub const MD_TYPE_DATA: u8 = 0x11;
pub const MD_TYPE_COMMIT: u8 = 0x12;
pub const MD_TYPE_DELETE: u8 = 0x13;
pub const MD_TYPE_QUERY: u8 = 0x14;
pub const MD_TYPE_PLAY: u8 = 0x15;
pub const MD_TYPE_STOP: u8 = 0x16;
pub const MD_TYPE_ABORT: u8 = 0x17;
pub const MD_TYPE_FW_BEGIN: u8 = 0x20;
pub const MD_TYPE_FW_DATA: u8 = 0x21;
pub const MD_TYPE_FW_COMMIT: u8 = 0x22;
pub const MD_TYPE_FW_ABORT: u8 = 0x23;

pub const MD_FLAG_ACK: u8 = 0x01;
pub const MD_FLAG_ERR: u8 = 0x02;
pub const MD_FLAG_STREAM_PAUSED: u8 = 0x04;

pub const MD_ERR_BAD_VERSION: u8 = 0x01;
pub const MD_ERR_BAD_LEN: u8 = 0x02;
pub const MD_ERR_BAD_CRC: u8 = 0x03;
pub const MD_ERR_UNSUPPORTED: u8 = 0x04;
pub const MD_ERR_NO_SPACE: u8 = 0x05;
pub const MD_ERR_BAD_STATE: u8 = 0x06;
pub const MD_ERR_BAD_OFFSET: u8 = 0x07;
pub const MD_ERR_BAD_ASSET: u8 = 0x08;
pub const MD_ERR_FLASH_ERR: u8 = 0x09;
pub const MD_ERR_NOT_FOUND: u8 = 0x0A;
pub const MD_ERR_DIR_FULL: u8 = 0x0B;

// ---------------------------------------------------------------------------
// Media constants (asset / preview frame geometry)
// ---------------------------------------------------------------------------

pub const MEDIA_ASSET_MAGIC: &[u8; 4] = b"MED1";
pub const MEDIA_ASSET_VERSION: u8 = 1;
pub const MEDIA_ASSET_TYPE_IMAGE: u8 = 1;
pub const MEDIA_ASSET_TYPE_GIF: u8 = 2;
pub const MEDIA_FRAME_WIDTH: usize = 128;
pub const MEDIA_FRAME_HEIGHT: usize = 32;
pub const MEDIA_FRAME_BYTES: usize = 512;
pub const MEDIA_FRAME_FLAG_DELTA: u16 = 0x0001;
pub const MEDIA_FRAME_FLAG_RAW: u16 = 0x0002;

// ---------------------------------------------------------------------------
// Calibration / travel constants
// ---------------------------------------------------------------------------

pub const MAG_CALIB_DEFAULT_PRESS: u16 = 2340;
pub const MAG_CALIB_DEFAULT_RELEASE: u16 = 1755;
pub const MAG_CALIB_DEFAULT_PRESS_MM: f64 = 2.0;
pub const MAG_CALIB_DEFAULT_RELEASE_MM: f64 = 1.5;
pub const MAG_CALIB_DEFAULT_RT_SENSITIVITY_MM: f64 = 0.15;
pub const MAG_CALIB_DEFAULT_RT_DELTA_MM: f64 = MAG_CALIB_DEFAULT_RT_SENSITIVITY_MM;
pub const MAG_CALIB_TRAVEL_MAX: u16 = 4095;
pub const MAG_CALIB_TRAVEL_MM: f64 = 3.5;

// ---------------------------------------------------------------------------
// Legacy AA 55 Vendor OUT commands
// ---------------------------------------------------------------------------

pub const CMD_ADC4_PRESS: u8 = 0x00;
pub const CMD_ADC4_RELEASE: u8 = 0x01;
pub const CMD_ADC1_PRESS: u8 = 0x02;
pub const CMD_ADC1_RELEASE: u8 = 0x03;
pub const CMD_ADC2_PRESS: u8 = 0x04;
pub const CMD_ADC2_RELEASE: u8 = 0x05;
pub const CMD_ADC3_PRESS: u8 = 0x06;
pub const CMD_ADC3_RELEASE: u8 = 0x07;
pub const CMD_RT_SWITCH: u8 = 0x10;
pub const CMD_RT_SENSITIVITY_BY_SLOT: [u8; 4] = [0x11, 0x12, 0x13, 0x14];
pub const CMD_RT_RELEASE_BY_SLOT: [u8; 4] = CMD_RT_SENSITIVITY_BY_SLOT;
pub const CMD_RT_PRESS_BY_SLOT: [u8; 4] = [0x15, 0x16, 0x17, 0x18];
pub const CMD_COMMIT_FLASH: u8 = 0x20;
pub const CMD_REQUEST_PARAMS: u8 = 0x21;

pub const CMD_CALIB: u8 = 0x40;
pub const CAL_PHASE_START: u8 = 0x00;
pub const CAL_PHASE_REST: u8 = 0x01;
pub const CAL_PHASE_BOTTOM: u8 = 0x02;
pub const CAL_PHASE_CLEAR: u8 = 0x03;
pub const CAL_PHASE_AUTO_START: u8 = 0x04;
pub const CAL_PHASE_AUTO_ABORT: u8 = 0x05;
pub const CMD_CALIB_CLEAR_ALL: u8 = 0x41;

pub const CMD_SET_REPORT_RATE: u8 = 0x50;
pub const REPORT_RATE_1K_HZ: u32 = 1000;
pub const REPORT_RATE_8K_HZ: u32 = 8000;
pub const REPORT_RATE_CODE_1K: u8 = 0x00;
pub const REPORT_RATE_CODE_8K: u8 = 0x01;

pub const CAL_REPORT_UI_IDLE: u8 = 0;
pub const CAL_REPORT_UI_WAIT_REST: u8 = 1;
pub const CAL_REPORT_UI_PRESS_BOTTOM: u8 = 2;
pub const CAL_REPORT_UI_RELEASE: u8 = 3;
pub const CAL_REPORT_UI_SUCCESS: u8 = 4;
pub const CAL_REPORT_ERR_FLAG: u8 = 0x80;

/// The Python CAL_UI_STATUS_TEXT mapping (same order and identical UTF-8 text).
pub const CAL_UI_STATUS_TEXT: [(u8, &str); 4] = [
    (CAL_REPORT_UI_WAIT_REST, "等待静止…"),
    (CAL_REPORT_UI_PRESS_BOTTOM, "请按到底…"),
    (CAL_REPORT_UI_RELEASE, "请松开…"),
    (CAL_REPORT_UI_SUCCESS, "已校准（请保存）"),
];

/// The Python CAL_ERROR_TEXT mapping (same order and identical UTF-8 text).
pub const CAL_ERROR_TEXT: [(u8, &str); 7] = [
    (1, "无效通道"),
    (2, "状态错误"),
    (3, "行程过小"),
    (4, "ADC 越界"),
    (5, "未采静止点"),
    (6, "静止超时"),
    (7, "按压超时"),
];

/// Slot 0..3 (CH1..CH4 / ADC0..3) to press command.
pub const CMD_PRESS_BY_SLOT: [u8; 4] = [0x00, 0x02, 0x04, 0x06];
/// Slot 0..3 (CH1..CH4 / ADC0..3) to release command.
pub const CMD_RELEASE_BY_SLOT: [u8; 4] = [0x01, 0x03, 0x05, 0x07];
/// Slot 0..3 to usage-keycode command.
pub const CMD_SET_USAGE_BY_SLOT: [u8; 4] = [0x30, 0x31, 0x32, 0x33];
/// EC11 encoder button HID usage command (AA 55 34 usage 00 chk 00).
pub const CMD_SET_ENC_KEY: u8 = 0x34;
/// EC11 encoder knob CW/CCW action command (AA 55 35 cw ccw chk 00).
pub const CMD_SET_ENC_KNOB: u8 = 0x35;
/// Default EC11 button HID usage (Esc = 0x29).
pub const DEFAULT_ENC_KEY_USAGE: u8 = 0x29;

/// EC11 knob single-direction action code (shared with firmware encoder.h).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum EncKnobAction {
    Up = 0,
    Down = 1,
    VolUp = 2,
    VolDown = 3,
}

impl EncKnobAction {
    pub const ALL: [Self; 4] = [Self::Up, Self::Down, Self::VolUp, Self::VolDown];

    pub fn from_code(code: u8) -> Option<Self> {
        match code {
            0 => Some(Self::Up),
            1 => Some(Self::Down),
            2 => Some(Self::VolUp),
            3 => Some(Self::VolDown),
            _ => None,
        }
    }

    pub fn code(self) -> u8 {
        self as u8
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Up => "上 ↑",
            Self::Down => "下 ↓",
            Self::VolUp => "音量 +",
            Self::VolDown => "音量 -",
        }
    }
}

/// Complete keymap read back via MD_TYPE_GET_KEYMAP (0x04).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeymapConfig {
    pub slot_usage: [u8; 4],
    pub enc_key_usage: u8,
    pub enc_cw_action: EncKnobAction,
    pub enc_ccw_action: EncKnobAction,
}

/// UI label order -> firmware travel_pos index. Intentionally asymmetric:
/// do not "fix" it and do not apply it to the raw telemetry arrays.
///
/// device_service.py: UI_TO_FW_SLOT = (3, 0, 1, 2)
pub const UI_TO_FW_SLOT: [usize; 4] = [3, 0, 1, 2];

// ---------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ProtocolError {
    #[error("MD payload too long: {len} > {max}")]
    MdPayloadTooLong { len: usize, max: usize },
    #[error("FW_DATA chunk must be 1..{max} bytes")]
    FwDataChunkLength { len: usize, max: usize },
    #[error("press and release must have 4 elements each")]
    PressReleaseLength,
    #[error("{name} must have 4 elements when provided")]
    ParamLength { name: &'static str, got: usize },
    #[error("use either rt_sensitivity or rt_release/rt_press, not both")]
    ConflictingRtMode,
    #[error("Vendor OUT payload too long: {len} > {report_len}")]
    VendorOutTooLong { len: usize, report_len: usize },
}

// ---------------------------------------------------------------------------
// Legacy AA 55 Vendor OUT builders
// ---------------------------------------------------------------------------

/// AA 55 | cmd | val_lo | val_hi | checksum | 00  (7 bytes).
pub fn build_vendor_out_threshold(cmd: u8, value: u16) -> Vec<u8> {
    let lo = (value & 0xFF) as u8;
    let hi = (value >> 8) as u8;
    let chk = cmd.wrapping_add(lo).wrapping_add(hi);
    vec![0xAA, 0x55, cmd, lo, hi, chk, 0x00]
}

/// AA 55 | cmd | usage | 0x00 | checksum | 00  (7 bytes).
pub fn build_vendor_out_slot_usage(cmd: u8, usage_keycode: u8) -> Vec<u8> {
    build_vendor_out_threshold(cmd, u16::from(usage_keycode))
}

/// AA 55 | 0x34 | usage | 0x00 | checksum | 00  (7 bytes).
pub fn build_vendor_out_enc_key(usage_keycode: u8) -> Vec<u8> {
    build_vendor_out_slot_usage(CMD_SET_ENC_KEY, usage_keycode)
}

/// AA 55 | 0x35 | cw_action | ccw_action | checksum | 00  (7 bytes).
pub fn build_vendor_out_enc_knob(cw: EncKnobAction, ccw: EncKnobAction) -> Vec<u8> {
    let val = u16::from(cw.code()) | (u16::from(ccw.code()) << 8);
    build_vendor_out_threshold(CMD_SET_ENC_KNOB, val)
}

/// AA 55 | 0x10 | 0x01 on / 0x02 off | checksum | 00  (6 bytes).
pub fn build_vendor_out_rt_switch(on: bool) -> Vec<u8> {
    let sw = if on { 0x01u8 } else { 0x02u8 };
    let chk = CMD_RT_SWITCH.wrapping_add(sw);
    vec![0xAA, 0x55, CMD_RT_SWITCH, sw, chk, 0x00]
}

/// AA 55 | 0x20 | checksum | 00  (5 bytes).
pub fn build_vendor_out_commit_flash() -> Vec<u8> {
    vec![0xAA, 0x55, CMD_COMMIT_FLASH, CMD_COMMIT_FLASH, 0x00]
}

/// AA 55 | 0x21 | checksum | 00  (5 bytes).
pub fn build_vendor_out_request_params() -> Vec<u8> {
    vec![0xAA, 0x55, CMD_REQUEST_PARAMS, CMD_REQUEST_PARAMS, 0x00]
}

/// AA 55 | 0x40 | slot | phase | checksum | 00  (7 bytes).
pub fn build_vendor_out_calib(slot: u8, phase: u8) -> Vec<u8> {
    let chk = CMD_CALIB.wrapping_add(slot).wrapping_add(phase);
    vec![0xAA, 0x55, CMD_CALIB, slot, phase, chk, 0x00]
}

/// AA 55 | 0x41 | checksum | 00  (5 bytes).
pub fn build_vendor_out_calib_clear_all() -> Vec<u8> {
    vec![0xAA, 0x55, CMD_CALIB_CLEAR_ALL, CMD_CALIB_CLEAR_ALL, 0x00]
}

/// AA 55 | 0x50 | code (0 = 1000 Hz, 1 = 8000 Hz) | checksum | 00 (6 bytes).
/// Python selects the 8 kHz code when rate_hz >= REPORT_RATE_8K_HZ.
pub fn build_vendor_out_report_rate(rate_hz: u32) -> Vec<u8> {
    let code = if rate_hz >= REPORT_RATE_8K_HZ {
        REPORT_RATE_CODE_8K
    } else {
        REPORT_RATE_CODE_1K
    };
    let chk = CMD_SET_REPORT_RATE.wrapping_add(code);
    vec![0xAA, 0x55, CMD_SET_REPORT_RATE, code, chk, 0x00]
}

/// Build the exact frame sequence of Python write_all_params_and_commit:
///
/// 1. press/release thresholds for slots 0..3 (8 frames)
/// 2. optional usage keycodes for slots 0..3 (4 frames)
/// 3. RT switch (1 frame)
/// 4. optional rt_sensitivity or rt_release and rt_press (4 / 4 / 8 frames)
/// 5. optional report rate (1 frame)
/// 6. commit flash (1 frame)
///
/// No sleep / I/O is performed here. Length and conflict validation mirrors
/// the Python function, in the same order.
#[allow(clippy::too_many_arguments)]
pub fn build_all_params_and_commit_frames(
    press: &[u16],
    release: &[u16],
    rt_on: bool,
    usage: Option<&[u8]>,
    rt_sensitivity: Option<&[u16]>,
    rt_release: Option<&[u16]>,
    rt_press: Option<&[u16]>,
    report_rate_hz: Option<u32>,
) -> Result<Vec<Vec<u8>>, ProtocolError> {
    if press.len() != 4 || release.len() != 4 {
        return Err(ProtocolError::PressReleaseLength);
    }
    if let Some(v) = usage {
        if v.len() != 4 {
            return Err(ProtocolError::ParamLength {
                name: "usage",
                got: v.len(),
            });
        }
    }
    if let Some(v) = rt_sensitivity {
        if v.len() != 4 {
            return Err(ProtocolError::ParamLength {
                name: "rt_sensitivity",
                got: v.len(),
            });
        }
    }
    if let Some(v) = rt_release {
        if v.len() != 4 {
            return Err(ProtocolError::ParamLength {
                name: "rt_release",
                got: v.len(),
            });
        }
    }
    if let Some(v) = rt_press {
        if v.len() != 4 {
            return Err(ProtocolError::ParamLength {
                name: "rt_press",
                got: v.len(),
            });
        }
    }
    if rt_sensitivity.is_some() && (rt_release.is_some() || rt_press.is_some()) {
        return Err(ProtocolError::ConflictingRtMode);
    }

    let mut frames: Vec<Vec<u8>> = Vec::new();
    for slot in 0..4 {
        frames.push(build_vendor_out_threshold(
            CMD_PRESS_BY_SLOT[slot],
            press[slot],
        ));
        frames.push(build_vendor_out_threshold(
            CMD_RELEASE_BY_SLOT[slot],
            release[slot],
        ));
    }
    if let Some(v) = usage {
        for slot in 0..4 {
            frames.push(build_vendor_out_slot_usage(
                CMD_SET_USAGE_BY_SLOT[slot],
                v[slot],
            ));
        }
    }
    frames.push(build_vendor_out_rt_switch(rt_on));
    if let Some(v) = rt_sensitivity {
        for slot in 0..4 {
            frames.push(build_vendor_out_threshold(
                CMD_RT_SENSITIVITY_BY_SLOT[slot],
                v[slot],
            ));
        }
    }
    if let Some(v) = rt_release {
        for slot in 0..4 {
            frames.push(build_vendor_out_threshold(
                CMD_RT_RELEASE_BY_SLOT[slot],
                v[slot],
            ));
        }
    }
    if let Some(v) = rt_press {
        for slot in 0..4 {
            frames.push(build_vendor_out_threshold(
                CMD_RT_PRESS_BY_SLOT[slot],
                v[slot],
            ));
        }
    }
    if let Some(rate) = report_rate_hz {
        frames.push(build_vendor_out_report_rate(rate));
    }
    frames.push(build_vendor_out_commit_flash());
    Ok(frames)
}

/// Pad a short Vendor OUT payload with zeroes (Python default report_len=64).
/// Use pad_vendor_out for the normal 64-byte report length.
pub fn pad_vendor_out_to_length(
    payload: &[u8],
    report_len: usize,
) -> Result<Vec<u8>, ProtocolError> {
    if payload.len() > report_len {
        return Err(ProtocolError::VendorOutTooLong {
            len: payload.len(),
            report_len,
        });
    }
    let mut out = Vec::with_capacity(report_len);
    out.extend_from_slice(payload);
    out.resize(report_len, 0);
    Ok(out)
}

/// Convenience wrapper for pad_vendor_out_to_length(payload, VND_OUT_REPORT_LEN).
pub fn pad_vendor_out(payload: &[u8]) -> Result<Vec<u8>, ProtocolError> {
    pad_vendor_out_to_length(payload, VND_OUT_REPORT_LEN)
}

// ---------------------------------------------------------------------------
// Vendor IN (4F 55 telemetry) parser
// ---------------------------------------------------------------------------

/// Parsed 64-byte telemetry frame. Field names match the Python dict keys.
///
/// Optional fields are None exactly where the Python parser omits the key.
/// In particular v1..v3 never set travel_pos, v4..v6 never set adc_filter,
/// and v6 does not set slot_usage. Arrays are never slot-remapped: use
/// UI_TO_FW_SLOT only when translating UI indexes for OUT commands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Telemetry {
    pub fmt_ver: u8,
    pub seq: u32,
    pub tick_ms: u32,
    pub rate_hz: u16,
    pub keys_mask: u8,
    pub keys: [u8; 6],
    pub adc_delta: [i16; 4],
    pub adc_filter: [u16; 4],
    pub travel_pos: [u16; 4],
    pub enc_net_steps: i32,
    pub cal_valid_mask: u8,
    pub cal_status: u8,
    pub cal_active_slot: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub press_abs: Option<[u16; 4]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release_abs: Option<[u16; 4]>,
    pub rt_enable: u8,
    pub rt_release_delta: [u16; 4],
    pub rt_press_delta: [u16; 4],
    pub rt_sensitivity: [u16; 4],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot_usage: Option<[u8; 4]>,
}

impl Telemetry {
    /// Python stores rt_enable as an integer; this is only a convenience view.
    pub fn rt_enabled(&self) -> bool {
        self.rt_enable != 0
    }
}

#[inline]
fn u16_le(raw: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([raw[off], raw[off + 1]])
}

#[inline]
fn i16_le(raw: &[u8], off: usize) -> i16 {
    i16::from_le_bytes([raw[off], raw[off + 1]])
}

#[inline]
fn u32_le(raw: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([raw[off], raw[off + 1], raw[off + 2], raw[off + 3]])
}

#[inline]
fn i32_le(raw: &[u8], off: usize) -> i32 {
    i32::from_le_bytes([raw[off], raw[off + 1], raw[off + 2], raw[off + 3]])
}

#[inline]
fn u16x4_le(raw: &[u8], off: usize) -> [u16; 4] {
    [
        u16_le(raw, off),
        u16_le(raw, off + 2),
        u16_le(raw, off + 4),
        u16_le(raw, off + 6),
    ]
}

/// Parse a 4F 55 telemetry frame, supporting the Python v1..v6 rules.
///
/// Returns None for a frame shorter than 36 bytes, a bad magic or a version
/// outside 1..=6. A single leading zero Report ID byte is accepted when the
/// buffer is 65 bytes long. All length gates below intentionally match the
/// Python parser (including its defaults for truncated-but-valid headers).
pub fn parse_vendor_in_report(data: &[u8]) -> Option<Telemetry> {
    let raw: &[u8] = if data.len() == 65 && data[0] == 0 {
        &data[1..]
    } else {
        data
    };
    if raw.len() < 36 {
        return None;
    }
    if raw[0] != VND_IN_MAGIC[0] || raw[1] != VND_IN_MAGIC[1] {
        return None;
    }
    let fmt_ver = raw[2];
    if fmt_ver < VND_IN_FMT_VER_MIN || fmt_ver > VND_IN_FMT_VER_MAX {
        return None;
    }

    let mut keys = [0u8; 6];
    keys.copy_from_slice(&raw[16..22]);

    let mut t = Telemetry {
        fmt_ver,
        seq: u32_le(raw, 4),
        tick_ms: u32_le(raw, 8),
        rate_hz: u16_le(raw, 12),
        keys_mask: raw[3],
        keys,
        adc_delta: [
            i16_le(raw, 24),
            i16_le(raw, 26),
            i16_le(raw, 28),
            i16_le(raw, 30),
        ],
        adc_filter: [0; 4],
        travel_pos: [0; 4],
        enc_net_steps: 0,
        cal_valid_mask: 0,
        cal_status: 0,
        cal_active_slot: 0x0F,
        press_abs: None,
        release_abs: None,
        rt_enable: 0,
        rt_release_delta: [0; 4],
        rt_press_delta: [0; 4],
        rt_sensitivity: [0; 4],
        slot_usage: None,
    };

    if fmt_ver >= 0x06 {
        if raw.len() >= 64 {
            t.enc_net_steps = i32::from(i16_le(raw, 14));
            t.travel_pos = u16x4_le(raw, 24);
            t.press_abs = Some(u16x4_le(raw, 32));
            t.release_abs = Some(u16x4_le(raw, 40));
            t.rt_release_delta = u16x4_le(raw, 48);
            t.rt_press_delta = u16x4_le(raw, 56);
            t.cal_valid_mask = raw[22] & 0x0F;
            t.rt_enable = if (raw[22] & 0x80) != 0 { 1 } else { 0 };
            let cal_byte = raw[23];
            t.cal_status = cal_byte & 0x0F;
            t.cal_active_slot = (cal_byte >> 4) & 0x0F;
        }
    } else if fmt_ver >= 0x05 {
        if raw.len() >= 64 {
            t.travel_pos = u16x4_le(raw, 24);
            t.press_abs = Some(u16x4_le(raw, 32));
            t.release_abs = Some(u16x4_le(raw, 40));
            t.rt_release_delta = u16x4_le(raw, 48);
            t.rt_press_delta = u16x4_le(raw, 56);
            t.cal_valid_mask = raw[22] & 0x0F;
            t.rt_enable = if (raw[22] & 0x80) != 0 { 1 } else { 0 };
            let cal_byte = raw[23];
            t.cal_status = cal_byte & 0x0F;
            t.cal_active_slot = (cal_byte >> 4) & 0x0F;
            t.slot_usage = Some([raw[14], raw[15], 0, 0]);
        }
    } else if fmt_ver >= 0x04 {
        if raw.len() >= 64 {
            t.adc_filter = u16x4_le(raw, 32);
            t.travel_pos = u16x4_le(raw, 40);
            t.press_abs = Some(u16x4_le(raw, 48));
            t.release_abs = Some(u16x4_le(raw, 56));
            t.cal_valid_mask = raw[22];
            let cal_byte = raw[23];
            t.cal_status = cal_byte & 0x0F;
            t.cal_active_slot = (cal_byte >> 4) & 0x0F;
            t.slot_usage = Some([raw[14], raw[15], 0, 0]);
        }
    } else {
        // v1..v3
        if raw.len() >= 36 {
            t.enc_net_steps = i32_le(raw, 32);
        }
        if raw.len() >= 44 {
            t.adc_filter = u16x4_le(raw, 36);
        }
        if raw.len() >= 64 && fmt_ver >= 0x02 {
            t.press_abs = Some(u16x4_le(raw, 44));
            t.release_abs = Some(u16x4_le(raw, 52));
            t.rt_enable = raw[60];
            let v = u16_le(raw, 62);
            t.rt_release_delta = [v, v, v, v];
        }
        if raw.len() >= 24 && fmt_ver >= 0x03 {
            t.slot_usage = Some([raw[14], raw[15], raw[22], raw[23]]);
        }
    }

    // Python always sets rt_sensitivity to list(rt_release_delta).
    t.rt_sensitivity = t.rt_release_delta;
    Some(t)
}

// ---------------------------------------------------------------------------
// Calibration status text and mm <-> travel conversions
// ---------------------------------------------------------------------------

/// Python cal_status_text: status is a byte; bit 0x80 means error and the
/// low 7 bits select CAL_ERROR_TEXT. Unknown values fall back to the same
/// Chinese format strings as the reference.
pub fn cal_status_text(status: u8) -> String {
    if (status & CAL_REPORT_ERR_FLAG) != 0 {
        let err = status & 0x7F;
        for &(code, text) in CAL_ERROR_TEXT.iter() {
            if code == err {
                return text.to_string();
            }
        }
        format!("失败({status})")
    } else if status == CAL_REPORT_UI_IDLE {
        "校准中".to_string()
    } else {
        for &(code, text) in CAL_UI_STATUS_TEXT.iter() {
            if code == status {
                return text.to_string();
            }
        }
        format!("状态({status})")
    }
}

// Python does max(0.0, min(mm, MAG_CALIB_TRAVEL_MM)): NaN propagates through
// min() and then loses the max() comparison, yielding 0.0. Rust's f64::min /
// max discard NaN differently, so emulate Python's comparison order.
#[inline]
fn clamp_travel_mm(mm: f64) -> f64 {
    let mut m = mm;
    if MAG_CALIB_TRAVEL_MM < m {
        m = MAG_CALIB_TRAVEL_MM;
    }
    if m > 0.0 {
        m
    } else {
        0.0
    }
}

/// Convert a raw travel position to millimetres, clamping to 0..=4095.
/// Performs the same f64 operation order as Python: p * 3.5 / 4095.
pub fn travel_pos_to_mm(pos: impl Into<i64>) -> f64 {
    let p = pos.into().clamp(0, i64::from(MAG_CALIB_TRAVEL_MAX));
    p as f64 * MAG_CALIB_TRAVEL_MM / f64::from(MAG_CALIB_TRAVEL_MAX)
}

/// Convert millimetres to a raw travel position, clamped to 0..=3.5 mm.
/// Uses ties-to-even rounding exactly like Python's round(), not the
/// half-away-from-zero f64::round(). NaN behaves like the Python function
/// (the clamp yields 0.0).
pub fn mm_to_travel_pos(mm: f64) -> u16 {
    let m = clamp_travel_mm(mm);
    (m * f64::from(MAG_CALIB_TRAVEL_MAX) / MAG_CALIB_TRAVEL_MM).round_ties_even() as u16
}

/// Python format_mm: clamp to 0..=3.5 mm and format with two decimals.
pub fn format_mm(mm: f64) -> String {
    format!("{:.2}", clamp_travel_mm(mm))
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum MmThresholdError {
    #[error("请输入数值。")]
    Empty,
    #[error("请输入有效数字。")]
    NotANumber,
    #[error("须在 0～3.5 mm 之间。")]
    OutOfRange,
}

// Python float()/int() accept underscores between digits (e.g. 1_0).
// Rust's parser does not, so remove only valid between-digit underscores.
fn strip_numeric_underscores(s: &str) -> String {
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    for (i, &c) in chars.iter().enumerate() {
        if c == '_' {
            let prev_digit = i > 0 && chars[i - 1].is_ascii_digit();
            let next_digit = i + 1 < chars.len() && chars[i + 1].is_ascii_digit();
            if !(prev_digit && next_digit) {
                // Leave the underscore so the float parser rejects the input.
                out.push(c);
                continue;
            }
            continue;
        }
        out.push(c);
    }
    out
}

/// Python parse_mm_threshold: trim, parse float, require 0..=3.5 mm.
/// Like Python, NaN passes the range comparisons and is returned as NaN.
pub fn parse_mm_threshold(text: &str) -> Result<f64, MmThresholdError> {
    let s = text.trim();
    if s.is_empty() {
        return Err(MmThresholdError::Empty);
    }
    let cleaned = strip_numeric_underscores(s);
    let v: f64 = cleaned.parse().map_err(|_| MmThresholdError::NotANumber)?;
    if v < 0.0 || v > MAG_CALIB_TRAVEL_MM {
        return Err(MmThresholdError::OutOfRange);
    }
    Ok(v)
}

// ---------------------------------------------------------------------------
// MD frame CRC / builders / parser
// ---------------------------------------------------------------------------

/// CRC-16/CCITT-FALSE: poly 0x1021, init 0xFFFF, no reflection, xorout 0.
pub fn crc16_ccitt_false(data: &[u8]) -> u16 {
    crc16_ccitt_false_with_init(data, 0xFFFF)
}

/// Same CRC routine with a caller-provided initial value (Python init=).
pub fn crc16_ccitt_false_with_init(data: &[u8], init: u16) -> u16 {
    let mut crc = init;
    for &byte in data {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            if (crc & 0x8000) != 0 {
                crc = (crc << 1) ^ 0x1021;
            } else {
                crc <<= 1;
            }
        }
    }
    crc
}

/// A built MD report is always exactly 64 bytes.
pub type MdPacket = [u8; VND_OUT_REPORT_LEN];

/// Format an MD frame using the Python byte layout (header 16 bytes with
/// CRC, at most 48 payload bytes, zero padded to 64 bytes).
/// Returns Err(ProtocolError::MdPayloadTooLong) for payloads over 48 bytes.
#[allow(clippy::too_many_arguments)]
pub fn build_md_frame(
    msg_type: u8,
    payload: &[u8],
    session: u8,
    flags: u8,
    seq: u16,
    offset: u32,
    version: u8,
) -> Result<MdPacket, ProtocolError> {
    if payload.len() > MD_MAX_PAYLOAD_LEN {
        return Err(ProtocolError::MdPayloadTooLong {
            len: payload.len(),
            max: MD_MAX_PAYLOAD_LEN,
        });
    }
    Ok(encode_md_frame(
        msg_type, payload, session, flags, seq, offset, version,
    ))
}

// Internal infallible encoder for the fixed-size helpers below. The payload
// length is capped defensively so even a logic mistake cannot panic here.
fn encode_md_frame(
    msg_type: u8,
    payload: &[u8],
    session: u8,
    flags: u8,
    seq: u16,
    offset: u32,
    version: u8,
) -> MdPacket {
    let mut frame = [0u8; VND_OUT_REPORT_LEN];
    let n = payload.len().min(MD_MAX_PAYLOAD_LEN);
    frame[0] = MD_MAGIC[0];
    frame[1] = MD_MAGIC[1];
    frame[2] = version;
    frame[3] = msg_type;
    frame[4] = session;
    frame[5] = flags;
    frame[6..8].copy_from_slice(&seq.to_le_bytes());
    frame[8..12].copy_from_slice(&offset.to_le_bytes());
    frame[12..14].copy_from_slice(&(n as u16).to_le_bytes());
    frame[16..16 + n].copy_from_slice(&payload[..n]);
    let crc = crc16_ccitt_false_with_init(&frame[..14], 0xFFFF);
    let crc = crc16_ccitt_false_with_init(&frame[16..16 + n], crc);
    frame[14..16].copy_from_slice(&crc.to_le_bytes());
    frame
}

pub fn build_md_ping(session: u8, seq: u16) -> MdPacket {
    encode_md_frame(MD_TYPE_PING, &[], session, 0, seq, 0, MD_PROTO_VERSION)
}

pub fn build_md_get_keymap(session: u8, seq: u16) -> MdPacket {
    encode_md_frame(MD_TYPE_GET_KEYMAP, &[], session, 0, seq, 0, MD_PROTO_VERSION)
}

pub fn parse_keymap_payload(payload: &[u8]) -> Option<KeymapConfig> {
    if payload.len() < 7 {
        return None;
    }
    Some(KeymapConfig {
        slot_usage: [payload[0], payload[1], payload[2], payload[3]],
        enc_key_usage: payload[4],
        enc_cw_action: EncKnobAction::from_code(payload[5]).unwrap_or(EncKnobAction::Down),
        enc_ccw_action: EncKnobAction::from_code(payload[6]).unwrap_or(EncKnobAction::Up),
    })
}

/// enable_sensor_stream=true resumes 4F 55 telemetry; false pauses it.
pub fn build_md_stream_ctrl(enable_sensor_stream: bool, session: u8, seq: u16) -> MdPacket {
    let offset = if enable_sensor_stream { 0 } else { 1 };
    encode_md_frame(
        MD_TYPE_STREAM_CTRL,
        &[],
        session,
        0,
        seq,
        offset,
        MD_PROTO_VERSION,
    )
}

pub fn build_md_echo(
    payload: &[u8],
    session: u8,
    seq: u16,
    offset: u32,
) -> Result<MdPacket, ProtocolError> {
    build_md_frame(
        MD_TYPE_ECHO,
        payload,
        session,
        0,
        seq,
        offset,
        MD_PROTO_VERSION,
    )
}

pub fn build_md_start_store(
    asset_id: u8,
    asset_type: u8,
    asset_bytes: u32,
    crc32: u32,
    session: u8,
    seq: u16,
) -> MdPacket {
    let mut pl = [0u8; 12];
    pl[0] = asset_id;
    pl[1] = asset_type;
    // pl[2..4] stays 0 (the H in the Python <BBHII packing).
    pl[4..8].copy_from_slice(&asset_bytes.to_le_bytes());
    pl[8..12].copy_from_slice(&crc32.to_le_bytes());
    encode_md_frame(
        MD_TYPE_START_STORE,
        &pl,
        session,
        0,
        seq,
        0,
        MD_PROTO_VERSION,
    )
}

pub fn build_md_data(
    chunk: &[u8],
    offset: u32,
    session: u8,
    seq: u16,
) -> Result<MdPacket, ProtocolError> {
    build_md_frame(
        MD_TYPE_DATA,
        chunk,
        session,
        0,
        seq,
        offset,
        MD_PROTO_VERSION,
    )
}

pub fn build_md_commit(asset_bytes: u32, session: u8, seq: u16) -> MdPacket {
    encode_md_frame(
        MD_TYPE_COMMIT,
        &[],
        session,
        0,
        seq,
        asset_bytes,
        MD_PROTO_VERSION,
    )
}

pub fn build_md_delete(asset_id: u8, session: u8, seq: u16) -> MdPacket {
    encode_md_frame(
        MD_TYPE_DELETE,
        &[],
        session,
        0,
        seq,
        u32::from(asset_id),
        MD_PROTO_VERSION,
    )
}

pub fn build_md_query(index: u8, session: u8, seq: u16) -> MdPacket {
    encode_md_frame(
        MD_TYPE_QUERY,
        &[],
        session,
        0,
        seq,
        u32::from(index),
        MD_PROTO_VERSION,
    )
}

pub fn build_md_play(asset_id: u8, session: u8, seq: u16) -> MdPacket {
    encode_md_frame(
        MD_TYPE_PLAY,
        &[],
        session,
        0,
        seq,
        u32::from(asset_id),
        MD_PROTO_VERSION,
    )
}

pub fn build_md_stop(session: u8, seq: u16) -> MdPacket {
    encode_md_frame(MD_TYPE_STOP, &[], session, 0, seq, 0, MD_PROTO_VERSION)
}

pub fn build_md_abort(session: u8, seq: u16) -> MdPacket {
    encode_md_frame(MD_TYPE_ABORT, &[], session, 0, seq, 0, MD_PROTO_VERSION)
}

pub fn build_md_fw_begin(
    fw_size: u32,
    fw_crc32: u32,
    target_base: u32,
    session: u8,
    seq: u16,
) -> MdPacket {
    let mut pl = [0u8; 12];
    pl[0..4].copy_from_slice(&fw_size.to_le_bytes());
    pl[4..8].copy_from_slice(&fw_crc32.to_le_bytes());
    pl[8..12].copy_from_slice(&target_base.to_le_bytes());
    encode_md_frame(MD_TYPE_FW_BEGIN, &pl, session, 0, seq, 0, MD_PROTO_VERSION)
}

pub fn build_md_fw_data(
    chunk: &[u8],
    offset: u32,
    session: u8,
    seq: u16,
) -> Result<MdPacket, ProtocolError> {
    if chunk.is_empty() || chunk.len() > MD_MAX_PAYLOAD_LEN {
        return Err(ProtocolError::FwDataChunkLength {
            len: chunk.len(),
            max: MD_MAX_PAYLOAD_LEN,
        });
    }
    build_md_frame(
        MD_TYPE_FW_DATA,
        chunk,
        session,
        0,
        seq,
        offset,
        MD_PROTO_VERSION,
    )
}

pub fn build_md_fw_commit(fw_size: u32, fw_crc32: u32, session: u8, seq: u16) -> MdPacket {
    let mut pl = [0u8; 8];
    pl[0..4].copy_from_slice(&fw_size.to_le_bytes());
    pl[4..8].copy_from_slice(&fw_crc32.to_le_bytes());
    encode_md_frame(MD_TYPE_FW_COMMIT, &pl, session, 0, seq, 0, MD_PROTO_VERSION)
}

pub fn build_md_fw_abort(session: u8, seq: u16) -> MdPacket {
    encode_md_frame(MD_TYPE_FW_ABORT, &[], session, 0, seq, 0, MD_PROTO_VERSION)
}

/// True for MD magic, also accepting the optional leading zero Report ID.
/// Mirrors Python: a bare 2-byte b"MD" is considered an MD frame there too.
pub fn is_md_frame(data: &[u8]) -> bool {
    if data.len() >= 3 && data[0] == 0 && data[1] == MD_MAGIC[0] && data[2] == MD_MAGIC[1] {
        return true;
    }
    data.len() >= 2 && data[0] == MD_MAGIC[0] && data[1] == MD_MAGIC[1]
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PingInfo {
    pub proto_ver: u8,
    pub out_len: u8,
    pub in_len: u8,
    pub max_payload: u8,
    pub stream_enabled: bool,
    pub out_queue_usable: u8,
    pub rate_hz: u16,
}

/// Parsed MD frame. payload is empty (and crc_ok=false, calc_crc=0) when the
/// header claims a payload that is too large or truncated, matching Python.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MdFrame {
    pub version: u8,
    pub msg_type: u8,
    pub session: u8,
    pub flags: u8,
    pub is_ack: bool,
    pub is_err: bool,
    pub stream_paused: bool,
    pub seq: u16,
    pub offset: u32,
    pub payload_len: u16,
    pub payload: Vec<u8>,
    pub rx_crc: u16,
    pub calc_crc: u16,
    pub crc_ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub err_code: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ping: Option<PingInfo>,
}

/// Parse an MD frame; returns None for a short/bad-magic buffer. CRC mismatch
/// is reported through crc_ok=false rather than None, like the Python version.
pub fn parse_md_frame(data: &[u8]) -> Option<MdFrame> {
    let mut raw: &[u8] = data;
    if raw.len() == (VND_IN_REPORT_LEN + 1) && raw[0] == 0 {
        raw = &raw[1..];
    } else if raw.len() >= 3 && raw[0] == 0 && raw[1] == MD_MAGIC[0] && raw[2] == MD_MAGIC[1] {
        raw = &raw[1..];
    }
    if raw.len() < MD_HDR_LEN {
        return None;
    }
    if raw[0] != MD_MAGIC[0] || raw[1] != MD_MAGIC[1] {
        return None;
    }

    let version = raw[2];
    let msg_type = raw[3];
    let session = raw[4];
    let flags = raw[5];
    let seq = u16_le(raw, 6);
    let offset = u32_le(raw, 8);
    let payload_len = u16_le(raw, 12);
    let rx_crc = u16_le(raw, 14);

    let is_ack = (flags & MD_FLAG_ACK) != 0;
    let is_err = (flags & MD_FLAG_ERR) != 0;
    let stream_paused = (flags & MD_FLAG_STREAM_PAUSED) != 0;

    if usize::from(payload_len) > MD_MAX_PAYLOAD_LEN
        || raw.len() < MD_HDR_LEN + usize::from(payload_len)
    {
        return Some(MdFrame {
            version,
            msg_type,
            session,
            flags,
            is_ack,
            is_err,
            stream_paused,
            seq,
            offset,
            payload_len,
            payload: Vec::new(),
            rx_crc,
            calc_crc: 0,
            crc_ok: false,
            err_code: None,
            ping: None,
        });
    }

    let payload = &raw[MD_HDR_LEN..MD_HDR_LEN + usize::from(payload_len)];
    let calc_crc =
        crc16_ccitt_false_with_init(payload, crc16_ccitt_false_with_init(&raw[..14], 0xFFFF));
    let mut out = MdFrame {
        version,
        msg_type,
        session,
        flags,
        is_ack,
        is_err,
        stream_paused,
        seq,
        offset,
        payload_len,
        payload: payload.to_vec(),
        rx_crc,
        calc_crc,
        crc_ok: rx_crc == calc_crc,
        err_code: None,
        ping: None,
    };
    if is_err && payload_len >= 1 {
        out.err_code = Some(payload[0]);
    }
    if msg_type == MD_TYPE_PING && !is_err && payload_len >= 8 {
        out.ping = Some(PingInfo {
            proto_ver: payload[0],
            out_len: payload[1],
            in_len: payload[2],
            max_payload: payload[3],
            stream_enabled: payload[4] != 0,
            out_queue_usable: payload[5],
            rate_hz: u16_le(payload, 6),
        });
    }
    Some(out)
}

#[cfg(test)]
mod ec11_tests {
    use super::*;

    #[test]
    fn enc_key_and_knob_vendor_out_frames() {
        let f_key = build_vendor_out_enc_key(0x29);
        assert_eq!(f_key, vec![0xAA, 0x55, 0x34, 0x29, 0x00, 0x5D, 0x00]);

        let f_knob = build_vendor_out_enc_knob(EncKnobAction::VolUp, EncKnobAction::VolDown);
        assert_eq!(f_knob, vec![0xAA, 0x55, 0x35, 0x02, 0x03, 0x3A, 0x00]);
    }

    #[test]
    fn md_get_keymap_frame_and_parse() {
        let pkt = build_md_get_keymap(0, 7);
        let parsed = parse_md_frame(&pkt).expect("valid md frame");
        assert!(parsed.crc_ok);
        assert_eq!(parsed.msg_type, MD_TYPE_GET_KEYMAP);
        assert_eq!(parsed.seq, 7);
        assert_eq!(parsed.payload_len, 0);

        let km = parse_keymap_payload(&[0x1D, 0x1B, 0x06, 0x19, 0x2C, 2, 3, 0]).unwrap();
        assert_eq!(km.slot_usage, [0x1D, 0x1B, 0x06, 0x19]);
        assert_eq!(km.enc_key_usage, 0x2C);
        assert_eq!(km.enc_cw_action, EncKnobAction::VolUp);
        assert_eq!(km.enc_ccw_action, EncKnobAction::VolDown);
        assert!(parse_keymap_payload(&[1, 2, 3]).is_none());
    }
}
