//! Image pipeline / source-loader golden tests for src/core/media.rs.
//! All expected bytes come from the Python reference (Pillow 12.3.0).

mod media_support;

use image::{Rgba, RgbaImage};
use media_support::{manifest, read_fixture};
use o1c_studio::core::media::*;

fn white(w: u32, h: u32) -> RgbaImage {
    RgbaImage::from_pixel(w, h, Rgba([255, 255, 255, 255]))
}
fn black(w: u32, h: u32) -> RgbaImage {
    RgbaImage::from_pixel(w, h, Rgba([0, 0, 0, 255]))
}

// ---------------------------------------------------------------------------
// The big golden test: every case is Python media_codec.convert_media_file output.
// ---------------------------------------------------------------------------

#[test]
fn convert_media_file_matches_python_goldens() {
    let m = manifest();
    assert_eq!(m.pillow_version, "12.3.0");
    let mut failures: Vec<String> = Vec::new();
    for case in &m.cases {
        let path = media_support::fixture(&case.image);
        let got = match convert_media_file(&path, &case.options) {
            Ok(a) => a,
            Err(e) => {
                failures.push(format!("{}: convert error: {e}", case.name));
                continue;
            }
        };
        let expected = read_fixture(&case.expected_file);
        if got.data != expected {
            // Report the first differing byte for easier debugging.
            let pos = got
                .data
                .iter()
                .zip(expected.iter())
                .position(|(a, b)| a != b);
            failures.push(format!(
                "{}: MED1 mismatch (got {} B crc {:08x}, expected {} B crc {:08x}, first diff at {:?})",
                case.name,
                got.data.len(),
                got.crc32,
                expected.len(),
                case.stats.crc32,
                pos
            ));
            continue;
        }
        let expect = &case.stats;
        let checks: Vec<(&str, String, String)> = vec![
            (
                "asset_type",
                got.asset_type.to_string(),
                expect.asset_type.to_string(),
            ),
            ("label", got.label.clone(), expect.label.clone()),
            (
                "frame_count",
                got.frame_count.to_string(),
                expect.frame_count.to_string(),
            ),
            (
                "loop_count",
                got.loop_count.to_string(),
                expect.loop_count.to_string(),
            ),
            ("pages", got.pages.to_string(), expect.pages.to_string()),
            (
                "crc32",
                format!("{:08x}", got.crc32),
                format!("{:08x}", expect.crc32),
            ),
            (
                "raw_bytes",
                got.raw_bytes.to_string(),
                expect.raw_bytes.to_string(),
            ),
            (
                "rle_frames",
                got.rle_frames.to_string(),
                expect.rle_frames.to_string(),
            ),
            (
                "delta_frames",
                got.delta_frames.to_string(),
                expect.delta_frames.to_string(),
            ),
            (
                "raw_frames",
                got.raw_frames.to_string(),
                expect.raw_frames.to_string(),
            ),
            (
                "frame_delays_ms",
                format!("{:?}", got.frame_delays_ms),
                format!("{:?}", expect.frame_delays_ms),
            ),
        ];
        for (label, g, e) in checks {
            if g != e {
                failures.push(format!("{}: {label} got {g} expected {e}", case.name));
            }
        }
        if got.data.len() != expect.data_len {
            failures.push(format!("{}: data_len mismatch", case.name));
        }
    }
    assert!(
        failures.is_empty(),
        "golden failures:\n{}",
        failures.join("\n")
    );
    assert!(m.cases.len() >= 20, "expected a broad golden matrix");
}

#[test]
fn animation_golden_cases_cover_key_behaviors() {
    let m = manifest();
    let by_name = |n: &str| m.cases.iter().find(|c| c.name == n).unwrap();
    let d = by_name("gif_anim_default");
    assert_eq!(d.stats.asset_type, MEDIA_ASSET_TYPE_GIF);
    assert_eq!(d.stats.frame_count, 6);
    // Pillow duration list [30,70,0,130,50,200]: 0 becomes 100ms fallback.
    assert_eq!(d.stats.frame_delays_ms, vec![30, 70, 100, 130, 50, 200]);
    // speed_scale 0.25 => delay / 0.25 = delay*4
    assert_eq!(
        by_name("gif_anim_slow").stats.frame_delays_ms,
        vec![120, 280, 400, 520, 200, 800]
    );
    // max_frames=1 on an animated gif => single IMAGE asset
    let one = by_name("gif_anim_max1");
    assert_eq!(one.stats.asset_type, MEDIA_ASSET_TYPE_IMAGE);
    assert_eq!(one.stats.frame_count, 1);
    // an animated single-frame decode still used the alpha-on-black first frame path
    assert_eq!(
        by_name("gif_anim_tr_default").stats.asset_type,
        MEDIA_ASSET_TYPE_GIF
    );
    assert_eq!(by_name("gif_anim_tr_default").stats.frame_count, 5);
    // static GIF is IMAGE
    assert_eq!(
        by_name("gif_static_threshold").stats.asset_type,
        MEDIA_ASSET_TYPE_IMAGE
    );
    // label fallback: "media_sample_rgba"[:8] = "media_sa" -> upper "MEDIA_SA"
    assert_eq!(by_name("png_label_fallback").stats.label, "MEDIA_SA");
    // delta frames are exercised by the handmade transparent gif golden
    assert!(by_name("gif_anim_hand_tr").stats.delta_frames > 0);
    // animated WebP (image crate AnimationDecoder path) is a GIF asset too
    let wp = by_name("webp_anim_default");
    assert_eq!(wp.stats.asset_type, MEDIA_ASSET_TYPE_GIF);
    assert_eq!(wp.stats.frame_count, 4);
    assert_eq!(wp.stats.frame_delays_ms, vec![50, 80, 120, 200]);
}

// ---------------------------------------------------------------------------
// load_source_image
// ---------------------------------------------------------------------------

#[test]
fn load_source_image_matches_python_for_every_checked_image() {
    let m = manifest();
    for sc in &m.source_checks {
        let src = load_source_image(media_support::fixture(&sc.image))
            .unwrap_or_else(|e| panic!("{}: {e}", sc.image));
        assert_eq!(src.width, sc.width, "{} width", sc.image);
        assert_eq!(src.height, sc.height, "{} height", sc.image);
        assert_eq!(
            src.rgba.dimensions(),
            (sc.width, sc.height),
            "{} rgba dims",
            sc.image
        );
        assert_eq!(src.is_animated, sc.is_animated, "{} is_animated", sc.image);
        assert_eq!(src.frame_count, sc.frame_count, "{} frame_count", sc.image);
        let expected = read_fixture(&sc.rgba_file);
        assert_eq!(expected.len(), (sc.width * sc.height * 4) as usize);
        assert_eq!(
            src.rgba.as_raw(),
            &expected,
            "{}: first-frame RGBA differs",
            sc.image
        );
    }
}

// ---------------------------------------------------------------------------
// crop / geometry helpers (expected values printed from Python)
// ---------------------------------------------------------------------------

#[test]
fn default_4to1_crop_box_matches_python() {
    let cases: &[(u32, u32, CropBox)] = &[
        (0, 0, (0, 0, 1, 1)),
        (1, 1, (0, 0, 1, 1)),
        (4, 1, (0, 0, 4, 1)),
        (5, 1, (0, 0, 4, 1)),
        (6, 1, (1, 0, 5, 1)),
        (10, 1, (3, 0, 7, 1)),
        (11, 1, (3, 0, 7, 1)),
        (100, 50, (0, 12, 100, 37)),
        (160, 96, (0, 28, 160, 68)),
        (161, 96, (0, 28, 161, 68)),
        (163, 96, (0, 27, 163, 68)),
        (128, 32, (0, 0, 128, 32)),
        (32, 128, (0, 60, 32, 68)),
        (80, 100, (0, 40, 80, 60)),
        (300, 40, (70, 0, 230, 40)),
        (1920, 1080, (0, 300, 1920, 780)),
        (1080, 1920, (0, 825, 1080, 1095)),
        (2, 1, (0, 0, 2, 1)),
        (3, 1, (0, 0, 3, 1)),
        (7, 1, (1, 0, 5, 1)),
        (9, 1, (2, 0, 6, 1)),
        (2, 2, (0, 0, 2, 1)),
        (1, 100, (0, 49, 1, 50)),
    ];
    for &(w, h, expected) in cases {
        let got = default_4to1_crop_box(w, h);
        assert_eq!(got, expected, "default_4to1_crop_box({w},{h})");
        assert!(got.2 > got.0 && got.3 > got.1);
        assert!(got.0 >= 0 && got.1 >= 0);
        assert!(got.2 <= w.max(1) as i32 && got.3 <= h.max(1) as i32);
    }
}

#[test]
fn clamp_crop_box_matches_python() {
    let boxes: &[Option<CropBox>] = &[
        None,
        Some((0, 0, 10, 10)),
        Some((-5, -5, 999, 999)),
        Some((100, 100, 200, 200)),
        Some((50, 50, 10, 10)),
        Some((10, 10, 10, 10)),
        Some((-10, -10, -5, -5)),
        Some((5, 5, 5, 20)),
        Some((20, 20, 10, 30)),
    ];
    let expected_10x10: &[Option<CropBox>] = &[
        None,
        Some((0, 0, 10, 10)),
        Some((0, 0, 10, 10)),
        Some((9, 9, 10, 10)),
        Some((9, 9, 10, 10)),
        Some((9, 9, 10, 10)),
        Some((0, 0, 1, 1)),
        Some((5, 5, 6, 10)),
        Some((9, 9, 10, 10)),
    ];
    let expected_100x50: &[Option<CropBox>] = &[
        None,
        Some((0, 0, 10, 10)),
        Some((0, 0, 100, 50)),
        Some((99, 49, 100, 50)),
        Some((10, 10, 50, 50)),
        Some((10, 10, 11, 11)),
        Some((0, 0, 1, 1)),
        Some((5, 5, 6, 20)),
        Some((10, 20, 20, 30)),
    ];
    for (b, e) in boxes.iter().zip(expected_10x10.iter()) {
        assert_eq!(clamp_crop_box(*b, 10, 10), *e, "clamp 10x10 {b:?}");
    }
    for (b, e) in boxes.iter().zip(expected_100x50.iter()) {
        assert_eq!(clamp_crop_box(*b, 100, 50), *e, "clamp 100x50 {b:?}");
    }
    // zero width/height => None regardless of box
    for w in [0u32, 10] {
        for h in [0u32, 10] {
            if w == 0 || h == 0 {
                assert_eq!(clamp_crop_box(Some((0, 0, 10, 10)), w, h), None);
            }
        }
    }
}

// ---------------------------------------------------------------------------
// direct render_rgba_to_frame512 checks
// ---------------------------------------------------------------------------

#[test]
fn render_threshold_invert_and_alpha_rules() {
    let opts = ConvertOptions::default();
    assert_eq!(opts.threshold, 128);

    assert_eq!(
        render_rgba_to_frame512(&white(128, 32), &opts),
        vec![0xFFu8; 512]
    );
    assert_eq!(
        render_rgba_to_frame512(&black(128, 32), &opts),
        vec![0u8; 512]
    );

    let mut o = opts.clone();
    o.invert = true;
    assert_eq!(render_rgba_to_frame512(&white(128, 32), &o), vec![0u8; 512]);
    assert_eq!(
        render_rgba_to_frame512(&black(128, 32), &o),
        vec![0xFFu8; 512]
    );

    // threshold is ">= threshold" (gray 128 passes at 128, fails at 129)
    let gray128 = RgbaImage::from_pixel(128, 32, Rgba([128, 128, 128, 255]));
    let mut o = opts.clone();
    o.threshold = 128;
    assert_eq!(render_rgba_to_frame512(&gray128, &o), vec![0xFFu8; 512]);
    o.threshold = 129;
    assert_eq!(render_rgba_to_frame512(&gray128, &o), vec![0u8; 512]);

    // Image.convert("L") ignores alpha: transparent red is luma 76.
    let red0 = RgbaImage::from_pixel(128, 32, Rgba([255, 0, 0, 0]));
    let mut o = opts.clone();
    o.threshold = 76;
    assert_eq!(render_rgba_to_frame512(&red0, &o), vec![0xFFu8; 512]);
    o.threshold = 77;
    assert_eq!(render_rgba_to_frame512(&red0, &o), vec![0u8; 512]);

    // pure white / black under Floyd-Steinberg
    let mut o = opts.clone();
    o.dither = true;
    assert_eq!(
        render_rgba_to_frame512(&white(128, 32), &o),
        vec![0xFFu8; 512]
    );
    assert_eq!(render_rgba_to_frame512(&black(128, 32), &o), vec![0u8; 512]);
}

#[test]
fn contain_pads_with_black_and_centres() {
    let mut o = ConvertOptions::default();
    o.fit_mode = FitMode::Contain;
    // 40x20 white, contain => scale 1.6 => 64x32, centred horizontally at x=32..96
    let frame = render_rgba_to_frame512(&white(40, 20), &o);
    let mono = unpack_ssd1306_page_frame(&frame).unwrap();
    for y in 0..32usize {
        let row = &mono[y * 128..(y + 1) * 128];
        assert_eq!(row.iter().filter(|&&v| v != 0).count(), 64, "row {y}");
        assert!(row[..32].iter().all(|&v| v == 0));
        assert!(row[32..96].iter().all(|&v| v != 0));
        assert!(row[96..].iter().all(|&v| v == 0));
    }
}

#[test]
fn crop_box_is_applied_before_scaling() {
    // Left half white, right half black: a crop selecting one half selects one colour.
    let mut img = RgbaImage::new(256, 64);
    for y in 0..64 {
        for x in 0..256 {
            let c = if x < 128 { 255 } else { 0 };
            img.put_pixel(x, y, Rgba([c, c, c, 255]));
        }
    }
    let mut o = ConvertOptions::default();
    o.crop_box = Some((0, 0, 128, 64));
    assert_eq!(render_rgba_to_frame512(&img, &o), vec![0xFFu8; 512]);
    o.crop_box = Some((128, 0, 256, 64));
    assert_eq!(render_rgba_to_frame512(&img, &o), vec![0u8; 512]);
    // Reversed coordinates are normalised by clamp_crop_box.
    o.crop_box = Some((128, 64, 0, 0));
    assert_eq!(render_rgba_to_frame512(&img, &o), vec![0xFFu8; 512]);
    // Degenerate reversed point box is clamped to a 1x1 white pixel.
    o.crop_box = Some((1, 1, 1, 1));
    assert_eq!(render_rgba_to_frame512(&img, &o), vec![0xFFu8; 512]);
}

// ---------------------------------------------------------------------------
// error handling / format coverage
// ---------------------------------------------------------------------------

#[test]
fn missing_and_invalid_files_are_reported() {
    let missing = media_support::fixture("media_does_not_exist_12345.png");
    assert!(matches!(
        load_source_image(&missing),
        Err(MediaError::Io(_))
    ));
    assert!(matches!(
        convert_media_file(&missing, &ConvertOptions::default()),
        Err(MediaError::Io(_))
    ));

    let dir = tempfile::tempdir().unwrap();
    let bad = dir.path().join("media_not_an_image.bin");
    std::fs::write(&bad, b"this is not an image at all").unwrap();
    let err = load_source_image(&bad).unwrap_err();
    assert!(matches!(err, MediaError::Image(_)), "got {err:?}");
    let err2 = convert_media_file(&bad, &ConvertOptions::default()).unwrap_err();
    assert!(matches!(err2, MediaError::Image(_)), "got {err2:?}");
}

#[test]
fn max_frames_zero_yields_no_frames_error() {
    let png = media_support::fixture("media_sample_rgba.png");
    let mut o = ConvertOptions::default();
    o.max_frames = 0;
    assert_eq!(
        convert_media_file(&png, &o).unwrap_err(),
        MediaError::NoFrames
    );
    let gif = media_support::fixture("media_anim_pillow.gif");
    assert_eq!(
        convert_media_file(&gif, &o).unwrap_err(),
        MediaError::NoFrames
    );
}

#[test]
fn jpeg_is_supported_though_pixels_are_decoder_dependent() {
    let jpg = media_support::fixture("media_sample_rgb.jpg");
    let src = load_source_image(&jpg).unwrap();
    assert_eq!((src.width, src.height), (96, 64));
    assert!(!src.is_animated);
    assert_eq!(src.frame_count, 1);
    let o = ConvertOptions::default();
    let a = convert_media_file(&jpg, &o).unwrap();
    assert_eq!(a.frame_count, 1);
    assert_eq!(a.asset_type, MEDIA_ASSET_TYPE_IMAGE);
    assert!(
        a.data.len() > 56,
        "header + table + at least 1 payload byte"
    );
    assert_eq!(a.preview_frames.len(), 1);
    assert_eq!(a.raw_bytes, 512);
    assert_eq!(&a.data[..4], b"MED1");
}

#[test]
fn all_declared_formats_can_be_loaded() {
    for name in [
        "media_sample_rgba.png",
        "media_sample_rgb.png",
        "media_sample_rgb.bmp",
        "media_sample_rgb.webp",
        "media_sample_rgb.jpg",
        "media_static.gif",
        "media_anim_pillow.gif",
    ] {
        let src = load_source_image(media_support::fixture(name))
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(src.width > 0 && src.height > 0);
        assert_eq!(src.rgba.dimensions(), (src.width, src.height));
    }
}