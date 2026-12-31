#![allow(dead_code)]

use std::fs;
use std::path::PathBuf;

use o1c_studio::core::media::{ConvertOptions, EncodedAsset};
use serde::Deserialize;

pub fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name)
}

pub fn read_fixture(name: &str) -> Vec<u8> {
    fs::read(fixture(name)).unwrap_or_else(|e| panic!("cannot read fixture {name}: {e}"))
}

pub fn hex_to_bytes(s: &str) -> Vec<u8> {
    assert!(s.len() % 2 == 0, "hex string has odd length");
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

#[derive(Debug, Clone, Deserialize)]
pub struct Stats {
    pub data_len: usize,
    pub asset_type: u8,
    pub label: String,
    pub frame_count: usize,
    pub loop_count: u16,
    pub pages: usize,
    pub crc32: u32,
    pub raw_bytes: usize,
    pub rle_frames: usize,
    pub delta_frames: usize,
    pub raw_frames: usize,
    pub frame_delays_ms: Vec<u32>,
}

impl Stats {
    pub fn check(&self, a: &EncodedAsset, what: &str) {
        assert_eq!(a.data.len(), self.data_len, "{what}: data_len");
        assert_eq!(a.asset_type, self.asset_type, "{what}: asset_type");
        assert_eq!(a.label, self.label, "{what}: label");
        assert_eq!(a.frame_count, self.frame_count, "{what}: frame_count");
        assert_eq!(a.loop_count, self.loop_count, "{what}: loop_count");
        assert_eq!(a.pages, self.pages, "{what}: pages");
        assert_eq!(a.crc32, self.crc32, "{what}: crc32");
        assert_eq!(a.raw_bytes, self.raw_bytes, "{what}: raw_bytes");
        assert_eq!(a.rle_frames, self.rle_frames, "{what}: rle_frames");
        assert_eq!(a.delta_frames, self.delta_frames, "{what}: delta_frames");
        assert_eq!(a.raw_frames, self.raw_frames, "{what}: raw_frames");
        assert_eq!(
            a.frame_delays_ms, self.frame_delays_ms,
            "{what}: frame_delays_ms"
        );
        assert_eq!(
            a.preview_frames.len(),
            a.frame_count,
            "{what}: preview count"
        );
        for (i, f) in a.preview_frames.iter().enumerate() {
            assert_eq!(f.len(), 512, "{what}: preview frame {i} length");
        }
        assert_eq!(
            a.frame_delays_ms.len(),
            a.frame_count,
            "{what}: delays count"
        );
    }
}

#[derive(Debug, Clone, Deserialize)]
pub struct Case {
    pub name: String,
    pub image: String,
    pub options: ConvertOptions,
    pub expected_file: String,
    pub stats: Stats,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BuildFrame {
    pub hex: String,
    pub delay_ms: u32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BuildCase {
    pub name: String,
    pub asset_type: u8,
    pub label: String,
    pub loop_count: u16,
    pub frames: Vec<BuildFrame>,
    pub expected_file: String,
    pub stats: Stats,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DemoInfo {
    pub expected_file: String,
    pub stats: Stats,
    pub label: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DefaultO1c {
    pub file: String,
    pub crc32: u32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SourceCheck {
    pub image: String,
    pub width: u32,
    pub height: u32,
    pub is_animated: bool,
    pub frame_count: usize,
    pub rgba_file: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Manifest {
    pub pillow_version: String,
    pub demo: DemoInfo,
    pub default_o1c: DefaultO1c,
    pub cases: Vec<Case>,
    pub source_checks: Vec<SourceCheck>,
    pub build_cases: Vec<BuildCase>,
}

pub fn manifest() -> Manifest {
    serde_json::from_slice(&read_fixture("media_goldens.json"))
        .expect("media_goldens.json must deserialize")
}
