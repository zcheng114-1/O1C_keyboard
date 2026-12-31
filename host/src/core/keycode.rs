//! HID keyboard usage keycode helpers ported from o1c_studio.py.
//!
//! Public entry points:
//! - parse_usage_keycode: the Python parser (single chars, numeric/hex usage,
//!   ESC/ESCAPE/DOWN/UP special cases).
//! - lookup_key_bind: manual UI text to (usage, label), with the same Chinese
//!   validation messages as the Python function.
//! - usage_to_text: Python label mapping (including its 0x68..0x73 F13..F24
//!   fallback to the "0xNN" form).
//! - lookup_captured_key: optional egui::Key Debug-name helper. It has no
//!   egui dependency and returns None for tokens without a known HID usage.
//!
//! Fidelity note: the Python _USAGE_CHAR_TO_CODE table contains multi-char
//! aliases (F1..F24, INS, HOME, PAGEUP, MINUS, ...), but Python's
//! parse_usage_keycode only consults the table for one-character keys plus
//! the ESC/DOWN/UP special cases. Consequently Python lookup_key_bind rejects
//! F1, INSERT, HOME and similar words. To satisfy the Studio requirement that
//! manual text accepts F1..F24 and alias names, lookup_key_bind keeps the
//! Python-equivalent path first and then falls back to that full alias table
//! for multi-character tokens. parse_usage_keycode itself remains faithful to
//! Python and therefore still returns 0 for F1.

use thiserror::Error;

/// Chinese validation messages identical to lookup_key_bind in o1c_studio.py.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum KeyBindError {
    #[error("键码不能为空")]
    Empty,
    #[error("十六进制 HID 须在 0x00～0xFF")]
    HexOutOfRange,
    #[error("请输入 A~Z、0~9、F1~F12、Esc、Space、方向键或 0x1D")]
    Unrecognized,
}

fn digit_usage(c: char) -> Option<u8> {
    match c {
        '1'..='9' => Some(0x1E + (c as u8 - b'1')),
        '0' => Some(0x27),
        _ => None,
    }
}

// Port of the complete _USAGE_CHAR_TO_CODE table. The input must already be
// uppercased (Python does key = s.upper() before its map lookup). The table
// stores the same value for lower/upper ASCII letters after upper(), so only
// the uppercase branch is needed here.
fn token_usage_upper(key: &str) -> Option<u8> {
    let chars: Vec<char> = key.chars().collect();
    if chars.len() == 1 {
        let c = chars[0];
        if c.is_ascii_uppercase() {
            return Some(0x04 + (c as u8 - b'A'));
        }
        if let Some(v) = digit_usage(c) {
            return Some(v);
        }
    }

    // F1..F12 => 0x3A..0x45, F13..F24 => 0x68..0x73. The table only has the
    // canonical spellings F1..F24 (no leading zeroes).
    if let Some(rest) = key.strip_prefix('F') {
        if !rest.is_empty() && !rest.starts_with('0') && rest.bytes().all(|b| b.is_ascii_digit()) {
            if let Ok(n) = rest.parse::<u32>() {
                if (1..=12).contains(&n) {
                    return Some(0x3A + (n as u8 - 1));
                }
                if (13..=24).contains(&n) {
                    return Some(0x68 + (n as u8 - 13));
                }
            }
        }
    }

    let v = match key {
        "SPACE" | "SPC" | " " => 0x2C,
        "ENTER" | "RETURN" | "↵" => 0x28,
        "ESC" | "ESCAPE" => 0x29,
        "TAB" => 0x2B,
        "BACKSPACE" | "BS" | "DELETE_BACKSPACE" => 0x2A,
        "UP" | "↑" => 0x52,
        "DOWN" | "↓" => 0x51,
        "LEFT" | "←" => 0x50,
        "RIGHT" | "→" => 0x4F,
        "INSERT" | "INS" => 0x49,
        "DELETE" | "DEL" | "FORWARD_DELETE" => 0x4C,
        "HOME" => 0x4A,
        "END" => 0x4D,
        "PAGEUP" | "PGUP" => 0x4B,
        "PAGEDOWN" | "PGDN" => 0x4E,
        "-" | "DASH" | "MINUS" => 0x2D,
        "=" | "EQUAL" | "PLUS" => 0x2E,
        "[" | "LBRACKET" => 0x2F,
        "]" | "RBRACKET" => 0x30,
        "\\" | "BACKSLASH" => 0x31,
        ";" | "SEMICOLON" => 0x33,
        "'" | "APOSTROPHE" => 0x34,
        "\u{0060}" | "GRAVE" | "GRAVE_ACCENT" => 0x35,
        "," | "COMMA" => 0x36,
        "." | "DOT" => 0x37,
        "/" | "SLASH" => 0x38,
        _ => return None,
    };
    Some(v)
}

// Python int(s, 16) after the 0x prefix: hex digits with optional valid
// underscores. Python also allows one underscore immediately after the base
// prefix (e.g. int("0x_1A", 16)); every other underscore must sit between
// two hex digits. Returns None for invalid or oversized values.
fn parse_hex_after_prefix(s: &str) -> Option<u128> {
    let body = &s[2..];
    if body.is_empty() {
        return None;
    }
    let chars: Vec<char> = body.chars().collect();
    let mut cleaned = String::with_capacity(body.len());
    for (i, &c) in chars.iter().enumerate() {
        if c == '_' {
            let prev_ok = i == 0 || chars[i - 1].is_ascii_hexdigit();
            let next_ok = i + 1 < chars.len() && chars[i + 1].is_ascii_hexdigit();
            if !(prev_ok && next_ok) {
                return None;
            }
            continue;
        }
        if !c.is_ascii_hexdigit() {
            return None;
        }
        cleaned.push(c);
    }
    u128::from_str_radix(&cleaned, 16).ok()
}

/// Python parse_usage_keycode: convert manual text to a HID usage (0..255).
///
/// Empty text, "-" and "—" return 0. 0xNN hex and multi-digit decimal input
/// are read as a numeric usage when in range; a single digit is the matching
/// number key. One-character names map through the table. Exactly like the
/// Python implementation, multi-character aliases other than ESC/ESCAPE and
/// DOWN/UP return 0 here (lookup_key_bind extends those via the table).
pub fn parse_usage_keycode(text: &str) -> u8 {
    let s = text.trim();
    if s.is_empty() || s == "-" || s == "—" {
        return 0;
    }

    if s.starts_with("0x") || s.starts_with("0X") {
        if let Some(v) = parse_hex_after_prefix(s) {
            if v <= 255 {
                return v as u8;
            }
        }
    }

    // A single ASCII digit is a number key. Multiple digits are a numeric
    // usage keycode (e.g. "30" => 0x1E), exactly like Python's s.isdigit()
    // branch. (The Python isdigit() check is Unicode-aware; only ASCII digits
    // have a meaningful int() interpretation here.)
    if s.bytes().all(|b| b.is_ascii_digit()) {
        if s.len() == 1 {
            let c = s.chars().next().unwrap_or('0');
            return digit_usage(c).unwrap_or(0);
        }
        if let Ok(v) = s.parse::<u64>() {
            if v <= 255 {
                return v as u8;
            }
        }
    }

    let key = s.to_uppercase();

    // These three special cases exist in the Python function before the
    // single-character table lookup.
    if key == "ESCAPE" || key == "ESC" {
        return 0x29;
    }
    if key == "DOWN" || key == "↓" {
        return 0x51;
    }
    if key == "UP" || key == "↑" {
        return 0x52;
    }

    if key.chars().count() == 1 {
        return token_usage_upper(&key).unwrap_or(0);
    }

    0
}

/// Python usage_to_text: usage byte -> display label (exact Python labels).
pub fn usage_to_text(usage: u8) -> String {
    match usage {
        0x28 => return "Enter".to_string(),
        0x29 => return "Esc".to_string(),
        0x2A => return "Bksp".to_string(),
        0x2B => return "Tab".to_string(),
        0x2C => return "Space".to_string(),
        0x2D => return "-".to_string(),
        0x2E => return "=".to_string(),
        0x2F => return "[".to_string(),
        0x30 => return "]".to_string(),
        0x31 => return "\\".to_string(),
        0x33 => return ";".to_string(),
        0x34 => return "'".to_string(),
        0x35 => return "\u{0060}".to_string(),
        0x36 => return ",".to_string(),
        0x37 => return ".".to_string(),
        0x38 => return "/".to_string(),
        0x39 => return "Caps".to_string(),
        0x49 => return "Ins".to_string(),
        0x4A => return "Home".to_string(),
        0x4B => return "PgUp".to_string(),
        0x4C => return "Del".to_string(),
        0x4D => return "End".to_string(),
        0x4E => return "PgDn".to_string(),
        0x4F => return "→".to_string(),
        0x50 => return "←".to_string(),
        0x51 => return "↓".to_string(),
        0x52 => return "↑".to_string(),
        _ => {}
    }
    if (0x04..=0x1D).contains(&usage) {
        let c = (b'A' + (usage - 0x04)) as char;
        return c.to_string();
    }
    if (0x1E..=0x26).contains(&usage) {
        let c = (b'1' + (usage - 0x1E)) as char;
        return c.to_string();
    }
    if usage == 0x27 {
        return "0".to_string();
    }
    if (0x3A..=0x45).contains(&usage) {
        return format!("F{}", usage - 0x3A + 1);
    }
    if usage == 0 {
        return "—".to_string();
    }
    format!("0x{:02X}", usage)
}

fn lookup_alias(upper: &str) -> Option<(u8, &'static str)> {
    Some(match upper {
        "ESC" | "ESCAPE" => (0x29, "Esc"),
        "SPACE" => (0x2C, "Space"),
        "ENTER" | "RETURN" => (0x28, "Enter"),
        "TAB" => (0x2B, "Tab"),
        "BKSP" | "BACKSPACE" => (0x2A, "Bksp"),
        "→" | "RIGHT" => (0x4F, "→"),
        "←" | "LEFT" => (0x50, "←"),
        "↓" | "DOWN" => (0x51, "↓"),
        "↑" | "UP" => (0x52, "↑"),
        _ => return None,
    })
}

/// Python lookup_key_bind plus the table fallback described in the module
/// docs: a result is (usage, usage_to_text(usage)). It accepts A..Z, 0..9,
/// single-character punctuation, 0x00..0xFF, the Python alias list and, via
/// the extended table, F1..F24 / INS / HOME / PAGEUP / MINUS / ... aliases.
/// Empty input returns KeyBindError::Empty (Chinese text via Display).
pub fn lookup_key_bind(raw: &str) -> Result<(u8, String), KeyBindError> {
    let s = raw.trim();
    if s.is_empty() {
        return Err(KeyBindError::Empty);
    }

    if s.starts_with("0x") || s.starts_with("0X") {
        if let Some(v) = parse_hex_after_prefix(s) {
            if v <= 255 {
                let usage = v as u8;
                return Ok((usage, usage_to_text(usage)));
            }
        }
        return Err(KeyBindError::HexOutOfRange);
    }

    let u = s.to_uppercase();
    if let Some((usage, text)) = lookup_alias(&u) {
        return Ok((usage, text.to_string()));
    }

    if u.chars().count() == 1 {
        if let Some(ch) = u.chars().next() {
            if ch.is_ascii_uppercase() {
                let usage = 0x04 + (ch as u8 - b'A');
                return Ok((usage, ch.to_string()));
            }
        }
    }

    let code = parse_usage_keycode(s);
    if code > 0 {
        return Ok((code, usage_to_text(code)));
    }

    // Extended alias table fallback: only multi-character tokens. A lone "-"
    // keeps Python's "blank / invalid" meaning because parse_usage_keycode
    // explicitly treats it as empty (and single-char punctuation otherwise
    // already succeeded above).
    if u.chars().count() > 1 {
        if let Some(usage) = token_usage_upper(&u) {
            if usage > 0 {
                return Ok((usage, usage_to_text(usage)));
            }
        }
    }

    Err(KeyBindError::Unrecognized)
}

/// Optional helper for UI key-capture widgets (egui::Key Debug names, e.g.
/// "ArrowUp", "Escape", "Backspace", "Num5", "Equals", "OpenBracket").
/// No egui dependency: the UI can pass format!("{:?}", key). Returns the
/// same (usage, label) shape as lookup_key_bind, or None if unmapped.
/// Also accepts the manual text forms through lookup_key_bind as fallback.
pub fn lookup_captured_key(token: &str) -> Option<(u8, String)> {
    let name = token.trim();
    if name.is_empty() {
        return None;
    }
    let direct = match name {
        "ArrowUp" => Some(0x52u8),
        "ArrowDown" => Some(0x51),
        "ArrowLeft" => Some(0x50),
        "ArrowRight" => Some(0x4F),
        "Escape" => Some(0x29),
        "Enter" => Some(0x28),
        "Backspace" => Some(0x2A),
        "Tab" => Some(0x2B),
        "Space" => Some(0x2C),
        "Minus" => Some(0x2D),
        "Plus" | "Equals" => Some(0x2E),
        "OpenBracket" => Some(0x2F),
        "CloseBracket" => Some(0x30),
        "Backslash" => Some(0x31),
        "Semicolon" => Some(0x33),
        "Quote" => Some(0x34),
        "Backtick" => Some(0x35),
        "Comma" => Some(0x36),
        "Period" => Some(0x37),
        "Slash" => Some(0x38),
        "CapsLock" => Some(0x39),
        "Insert" => Some(0x49),
        "Home" => Some(0x4A),
        "PageUp" => Some(0x4B),
        "Delete" => Some(0x4C),
        "End" => Some(0x4D),
        "PageDown" => Some(0x4E),
        "Num0" => Some(0x27),
        "Num1" => Some(0x1E),
        "Num2" => Some(0x1F),
        "Num3" => Some(0x20),
        "Num4" => Some(0x21),
        "Num5" => Some(0x22),
        "Num6" => Some(0x23),
        "Num7" => Some(0x24),
        "Num8" => Some(0x25),
        "Num9" => Some(0x26),
        _ => None,
    };
    if let Some(usage) = direct {
        return Some((usage, usage_to_text(usage)));
    }
    // Letters A..Z, F1..F24 and the regular text aliases.
    lookup_key_bind(token).ok()
}
