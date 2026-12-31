//! Unit / golden tests for src/core/media.rs (pure codec layer).
//! Goldens were generated from the Python reference by
//! tests/fixtures/media_generate_goldens.py (Pillow 12.3.0).

mod media_support;

use media_support::{hex_to_bytes, manifest, read_fixture};
use o1c_studio::core::media::*;

fn u16_at(b: &[u8], off: usize) -> u16 {
    u16::from_le_bytes([b[off], b[off + 1]])
}
fn u32_at(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

// ---------------------------------------------------------------------------
// RLE
// ---------------------------------------------------------------------------

#[test]
fn rle_encode_decode_match_python_vectors() {
    let v: serde_json::Value =
        serde_json::from_slice(&read_fixture("media_rle_vectors.json")).unwrap();
    let vectors = v["vectors"].as_array().unwrap();
    assert!(!vectors.is_empty());
    for (i, item) in vectors.iter().enumerate() {
        let data = hex_to_bytes(item["data"].as_str().unwrap());
        let enc = hex_to_bytes(item["encoded"].as_str().unwrap());
        let got = rle_encode(&data);
        assert_eq!(
            got,
            enc,
            "vector {i}: rle_encode mismatch (len {})",
            data.len()
        );
        let dec = rle_decode(&enc, data.len()).unwrap();
        assert_eq!(dec, data, "vector {i}: rle_decode mismatch");
        if data.len() == 512 {
            assert_eq!(rle_decode_frame(&enc).unwrap(), data);
        }
    }
}

#[test]
fn rle_roundtrip_various_patterns() {
    // deterministic LCG data + structured runs
    let mut state: u64 = 0x9E3779B97F4A7C15;
    let mut next = || {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (state >> 33) as u32
    };
    let mut samples: Vec<Vec<u8>> = Vec::new();
    for len in [
        0usize, 1, 2, 3, 4, 127, 128, 129, 255, 256, 257, 511, 512, 1000, 4096,
    ] {
        samples.push((0..len).map(|_| (next() & 0xFF) as u8).collect());
    }
    let mut runs = Vec::new();
    for (v, n) in [
        (7u8, 1usize),
        (7, 2),
        (7, 3),
        (7, 128),
        (7, 129),
        (9, 5),
        (9, 4),
    ] {
        runs.extend(std::iter::repeat(v).take(n));
    }
    samples.push(runs.clone());
    samples.push(vec![0u8; 512]);
    samples.push(vec![255u8; 512]);

    for data in &samples {
        let enc = rle_encode(data);
        // spec: literal control 0..127 => count 1..128, repeat 0x80..0xFF => count 1..128
        let mut i = 0usize;
        let mut out_len = 0usize;
        while i < enc.len() {
            let ctrl = enc[i];
            let cnt = (ctrl & 0x7F) as usize + 1;
            i += 1;
            if ctrl & 0x80 == 0 {
                i += cnt;
            } else {
                i += 1;
            }
            out_len += cnt;
        }
        assert_eq!(i, enc.len(), "encoder emitted truncated block");
        assert_eq!(out_len, data.len());
        assert_eq!(rle_decode(&enc, data.len()).unwrap(), *data);
    }
}

#[test]
fn rle_decode_errors() {
    assert!(matches!(
        rle_decode(&[], 512),
        Err(MediaError::RleLengthMismatch {
            got: 0,
            expected: 512
        })
    ));
    // literal control 0 means 1 literal byte, but no byte follows
    assert_eq!(rle_decode(&[0x00], 512), Err(MediaError::RleLiteralOverrun));
    // literal claims 3 bytes, only 1 present
    assert_eq!(
        rle_decode(&[0x02, 0x41], 512),
        Err(MediaError::RleLiteralOverrun)
    );
    // repeat control with no value byte
    assert_eq!(rle_decode(&[0x80], 512), Err(MediaError::RleRepeatOverrun));
    // valid stream but wrong decoded length
    assert_eq!(
        rle_decode(&[0x00, 0x41], 512),
        Err(MediaError::RleLengthMismatch {
            got: 1,
            expected: 512
        })
    );
    assert_eq!(rle_decode(&[0x00, 0x41], 1).unwrap(), vec![0x41]);
    // repeat block decodes to cnt copies
    assert_eq!(rle_decode(&[0x82, 0xAB], 3).unwrap(), vec![0xAB; 3]);
    // empty expected length succeeds with empty input
    assert_eq!(rle_decode(&[], 0).unwrap(), Vec::<u8>::new());
}

// ---------------------------------------------------------------------------
// SSD1306 page packing
// ---------------------------------------------------------------------------

#[test]
fn ssd1306_pack_unpack_and_bit_order() {
    assert_eq!(pack_ssd1306_page_frame(&vec![0u8; 4096]), vec![0u8; 512]);
    assert_eq!(pack_ssd1306_page_frame(&vec![1u8; 4096]), vec![0xFFu8; 512]);

    let mut mono = vec![0u8; 4096];
    // row 0, x 0 -> page 0 byte 0 bit 0
    mono[0] = 1;
    // row 7, x 0 -> page 0 byte 0 bit 7
    mono[7 * 128] = 1;
    // row 8, x 5 -> page 1 byte 5 bit 0
    mono[8 * 128 + 5] = 1;
    // row 31, x 127 -> page 3 byte 127 bit 7
    mono[31 * 128 + 127] = 1;
    let packed = pack_ssd1306_page_frame(&mono);
    assert_eq!(packed[0], 0b1000_0001);
    assert_eq!(packed[128 + 5], 0b0000_0001);
    assert_eq!(packed[3 * 128 + 127], 0b1000_0000);
    assert_eq!(packed.iter().filter(|&&b| b != 0).count(), 3);

    // unpack is the exact inverse
    assert_eq!(unpack_ssd1306_page_frame(&packed).unwrap(), mono);

    // non-zero (truthy) pixels count as lit, like Python
    let mut mono2 = vec![0u8; 4096];
    mono2[3 * 128 + 4] = 42;
    assert_eq!(pack_ssd1306_page_frame(&mono2)[4], 1 << 3);

    // arbitrary roundtrip
    let mut st: u32 = 12345;
    let mut noise = vec![0u8; 4096];
    for v in noise.iter_mut() {
        st = st.wrapping_mul(1664525).wrapping_add(1013904223);
        *v = (st >> 24) as u8 & 1;
    }
    let p = pack_ssd1306_page_frame(&noise);
    assert_eq!(p.len(), 512);
    assert_eq!(unpack_ssd1306_page_frame(&p).unwrap(), noise);

    assert_eq!(unpack_ssd1306_page_frame(&[0u8; 511]), None);
    assert_eq!(unpack_ssd1306_page_frame(&[0u8; 513]), None);
}

#[test]
#[should_panic]
fn ssd1306_pack_rejects_wrong_pixel_length() {
    let _ = pack_ssd1306_page_frame(&[0u8; 100]);
}

// ---------------------------------------------------------------------------
// defaults / demo / constant
// ---------------------------------------------------------------------------

#[test]
fn default_o1c_frame_matches_python_pillow() {
    let m = manifest();
    let expected = read_fixture(&m.default_o1c.file);
    assert_eq!(expected.len(), 512);
    assert_eq!(default_o1c_frame().as_slice(), expected.as_slice());
    assert_eq!(&DEFAULT_O1C_FRAME[..], expected.as_slice());
    assert_eq!(crc32fast::hash(default_o1c_frame()), m.default_o1c.crc32);
    assert_eq!(m.default_o1c.crc32, 0x753b_799f);
    assert_eq!(DEFAULT_O1C_FRAME.len(), MEDIA_FRAME_BYTES);
}

#[test]
fn demo_asset_matches_python_golden_byte_for_byte() {
    let m = manifest();
    let a = build_demo_asset("DEMO");
    let expected = read_fixture(&m.demo.expected_file);
    assert_eq!(a.data.len(), 1175);
    assert_eq!(a.data, expected, "demo MED1 bytes differ from Python");
    assert_eq!(a.crc32, 0x2333_6f5a);
    assert_eq!(a.crc32, m.demo.stats.crc32);
    m.demo.stats.check(&a, "demo");
    assert_eq!(a.frame_count, 16);
    assert_eq!(a.rle_frames, 15);
    assert_eq!(a.delta_frames, 1);
    assert_eq!(a.raw_frames, 0);
    assert_eq!(a.pages, 1);
    assert_eq!(a.raw_bytes, 8192);
    assert!(a.frame_delays_ms.iter().all(|&d| d == 60));
    assert_eq!(a.label, "DEMO");

    // deterministic
    assert_eq!(build_demo_asset("DEMO").data, a.data);

    // custom label changes only the label & CRC, not frame count / structure
    let b = build_demo_asset("X");
    assert_eq!(b.label, "X");
    assert_eq!(b.frame_count, 16);
    assert_eq!(b.data.len(), a.data.len());
    assert_ne!(b.crc32, a.crc32);
}

#[test]
fn default_o1c_frame_is_stable_constant() {
    // Two calls return the same static pointer.
    let a = default_o1c_frame();
    let b = default_o1c_frame();
    assert!(std::ptr::eq(a, b));
    assert_eq!(a.as_ptr(), DEFAULT_O1C_FRAME.as_ptr());
}

// ---------------------------------------------------------------------------
// build_med1_asset goldens (RAW / DELTA / RLE, labels, delay clamping)
// ---------------------------------------------------------------------------

#[test]
fn build_med1_asset_matches_python_goldens() {
    let m = manifest();
    for bc in &m.build_cases {
        let frames: Vec<(Vec<u8>, u32)> = bc
            .frames
            .iter()
            .map(|f| (hex_to_bytes(&f.hex), f.delay_ms))
            .collect();
        let a = build_med1_asset(&frames, bc.asset_type, &bc.label, bc.loop_count)
            .unwrap_or_else(|e| panic!("build case {}: {e}", bc.name));
        let expected = read_fixture(&bc.expected_file);
        assert_eq!(a.data, expected, "build case {} bytes mismatch", bc.name);
        bc.stats.check(&a, &bc.name);
        assert_eq!(a.preview_frames.len(), frames.len());
        for (i, (f, _)) in frames.iter().enumerate() {
            assert_eq!(&a.preview_frames[i], f, "{}: preview frame {i}", bc.name);
        }
    }
    // sanity on the fixtures' coverage: RAW, RLE and DELTA all occur somewhere.
    let total_raw: usize = m.build_cases.iter().map(|c| c.stats.raw_frames).sum();
    let total_delta: usize = m.build_cases.iter().map(|c| c.stats.delta_frames).sum();
    let total_rle: usize = m.build_cases.iter().map(|c| c.stats.rle_frames).sum();
    assert!(total_raw > 0 && total_delta > 0 && total_rle > 0);
}

#[test]
fn build_med1_asset_label_cleaning_matches_python() {
    let m = manifest();
    let mixed = m.build_cases.iter().find(|c| c.name == "mixed").unwrap();
    // Python: "  MiXeD label!!  ".upper() filtered printable ASCII -> "  MIXED "
    assert_eq!(mixed.stats.label, "  MIXED ");
    let empty = m
        .build_cases
        .iter()
        .find(|c| c.name == "label_empty")
        .unwrap();
    assert_eq!(empty.stats.label, "ASSET");
}

#[test]
fn build_med1_asset_delay_clamping() {
    let m = manifest();
    let seed = m
        .build_cases
        .iter()
        .find(|c| c.name == "single_demo_frame")
        .map(|c| hex_to_bytes(&c.frames[0].hex))
        .unwrap();
    let delays = [0u32, 1, 14, 15, 16, 65534, 65535, 65536, 1_000_000];
    let frames: Vec<(Vec<u8>, u32)> = delays.iter().map(|&d| (seed.clone(), d)).collect();
    let a = build_med1_asset(&frames, MEDIA_ASSET_TYPE_IMAGE, "DELAY", 3).unwrap();
    let expected: Vec<u32> = delays
        .iter()
        .map(|&d| if d == 0 { 100 } else { d.clamp(15, 65535) })
        .collect();
    assert_eq!(a.frame_delays_ms, expected);
    assert_eq!(a.frame_count, delays.len());
    assert_eq!(a.loop_count, 3);
    // frame table delay fields
    for (i, &d) in expected.iter().enumerate() {
        assert_eq!(u16_at(&a.data, 40 + i * 16 + 6), d as u16);
    }
}

#[test]
fn build_med1_asset_errors() {
    assert_eq!(
        build_med1_asset(&[], 1, "X", 0).unwrap_err(),
        MediaError::NoFrames
    );
    let good = vec![0u8; 512];
    let bad = vec![0u8; 511];
    let frames = vec![(good.clone(), 100), (bad.clone(), 100)];
    match build_med1_asset(&frames, 1, "X", 0) {
        Err(MediaError::FrameLength { index, len }) => {
            assert_eq!(index, 1);
            assert_eq!(len, 511);
        }
        other => panic!("expected FrameLength, got {other:?}"),
    }
    // error Display text
    assert_eq!(MediaError::NoFrames.to_string(), "至少需要 1 帧数据");
    assert_eq!(
        MediaError::RleLengthMismatch {
            got: 3,
            expected: 512
        }
        .to_string(),
        "RLE decoded length 3 != 512"
    );
    assert_eq!(
        MediaError::FrameLength { index: 2, len: 4 }.to_string(),
        "frame[2] length 4 != 512"
    );
}

// ---------------------------------------------------------------------------
// MED1 layout checks (parse the golden demo bytes)
// ---------------------------------------------------------------------------

#[test]
fn med1_demo_layout_frames_and_crc() {
    let a = build_demo_asset("DEMO");
    let d = &a.data;

    assert_eq!(&d[0..4], b"MED1");
    assert_eq!(d[4], MEDIA_ASSET_VERSION);
    assert_eq!(d[5], MEDIA_ASSET_TYPE_GIF);
    assert_eq!(d[5], 2);
    assert_eq!(d[6], 128);
    assert_eq!(d[7], 32);
    assert_eq!(u16_at(d, 8) as usize, 16);
    assert_eq!(u16_at(d, 10), 0);
    assert_eq!(u32_at(d, 12), 40);
    assert_eq!(u32_at(d, 16), 40 + 16 * 16);
    assert_eq!(u32_at(d, 20) as usize, d.len());
    assert_eq!(u16_at(d, 24), 0);
    assert_eq!(&d[26..34], b"DEMO\0\0\0\0");
    assert_eq!(u16_at(d, 34), 0);
    assert_eq!(u32_at(d, 36), a.crc32);

    // header CRC: hash of bytes [0..36] + [40..]
    let mut h = crc32fast::Hasher::new();
    h.update(&d[..36]);
    h.update(&d[40..]);
    assert_eq!(h.finalize(), a.crc32);

    // walk the frame table and decode every payload back to preview frames
    let table_off = 40usize;
    let data_off = 40 + 16 * 16;
    let mut cursor = data_off;
    let mut prev: Option<Vec<u8>> = None;
    let mut flags_seen = [0usize; 3];
    for i in 0..16usize {
        let e = table_off + i * 16;
        let off = u32_at(d, e) as usize;
        let len = u16_at(d, e + 4) as usize;
        let delay = u16_at(d, e + 6);
        let flags = u16_at(d, e + 8);
        let decoded_crc = u32_at(d, e + 10);
        let reserved = u16_at(d, e + 14);
        assert_eq!(off, cursor, "frame {i} payload not contiguous");
        assert_eq!(reserved, 0);
        assert_eq!(delay, 60);
        assert!(cursor + len <= d.len());
        let payload = &d[off..off + len];
        let decoded: Vec<u8> = if flags & MEDIA_FRAME_FLAG_RAW != 0 {
            flags_seen[2] += 1;
            assert_eq!(len, 512);
            payload.to_vec()
        } else {
            let mut buf = rle_decode(payload, 512).unwrap();
            if flags & MEDIA_FRAME_FLAG_DELTA != 0 {
                flags_seen[1] += 1;
                let p = prev.as_ref().expect("delta without previous frame");
                for (a, b) in buf.iter_mut().zip(p.iter()) {
                    *a ^= *b;
                }
            } else {
                flags_seen[0] += 1;
            }
            buf
        };
        assert_eq!(decoded, a.preview_frames[i], "frame {i} decode mismatch");
        assert_eq!(crc32fast::hash(&decoded), decoded_crc);
        assert!(flags <= MEDIA_FRAME_FLAG_RAW | MEDIA_FRAME_FLAG_DELTA);
        cursor = off + len;
        prev = Some(decoded);
    }
    assert_eq!(cursor, d.len(), "payload must end at data end");
    assert_eq!(flags_seen, [a.rle_frames, a.delta_frames, a.raw_frames]);
    assert_eq!(flags_seen, [15, 1, 0]);
}

#[test]
fn med1_first_entry_is_classified_as_expected() {
    // A frame that cannot be compressed is stored RAW (strict < 512 rule).
    let mut st: u64 = 7;
    let mut noise = vec![0u8; 512];
    for v in noise.iter_mut() {
        st = st
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        *v = (st >> 33) as u8;
    }
    let rle = rle_encode(&noise);
    assert!(
        rle.len() >= 512,
        "noise should not RLE-compress (got {})",
        rle.len()
    );
    let a = build_med1_asset(&[(noise.clone(), 100)], MEDIA_ASSET_TYPE_IMAGE, "N", 0).unwrap();
    assert_eq!(a.raw_frames, 1);
    assert_eq!(a.rle_frames, 0);
    assert_eq!(u16_at(&a.data, 40 + 8), MEDIA_FRAME_FLAG_RAW);
    assert_eq!(u16_at(&a.data, 40 + 4) as usize, 512);
    // payload equals raw frame for RAW
    assert_eq!(&a.data[56..56 + 512], noise.as_slice());
}

// ---------------------------------------------------------------------------
// option / enum defaults
// ---------------------------------------------------------------------------

#[test]
fn convert_options_defaults_match_python_signature() {
    let o = ConvertOptions::default();
    assert_eq!(o.label, "");
    assert_eq!(o.loop_count, 0);
    assert_eq!(o.threshold, 128);
    assert!(!o.dither);
    assert!(!o.invert);
    assert_eq!(o.fit_mode, FitMode::Cover);
    assert_eq!(o.speed_scale, 1.0);
    assert_eq!(o.max_frames, 180);
    assert_eq!(o.crop_box, None);
    assert_eq!(ConvertOptions::new(), o);
}

#[test]
fn fit_mode_parse_is_python_compatible() {
    assert_eq!(FitMode::default(), FitMode::Cover);
    assert_eq!(FitMode::from_mode_str("contain"), FitMode::Contain);
    assert_eq!(FitMode::from_mode_str("CONTAIN"), FitMode::Contain);
    assert_eq!(FitMode::from_mode_str(" contain "), FitMode::Contain);
    assert_eq!(FitMode::from_mode_str("cover"), FitMode::Cover);
    assert_eq!(FitMode::from_mode_str("bogus"), FitMode::Cover);
    assert_eq!(FitMode::from_mode_str(""), FitMode::Cover);
    assert_eq!(FitMode::from("contain"), FitMode::Contain);
    assert_eq!("contain".parse::<FitMode>().unwrap(), FitMode::Contain);
    assert_eq!(FitMode::Contain.as_str(), "contain");
    assert_eq!(FitMode::Cover.as_str(), "cover");
    assert_eq!(FitMode::Contain.to_string(), "contain");
}