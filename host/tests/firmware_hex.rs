//! Golden + edge-case tests for src/core/firmware.rs.
//! Goldens were generated from hex_firmware.py by
//! tests/fixtures/firmware_generate_goldens.py.

use std::fs;
use std::path::PathBuf;

use o1c_studio::core::firmware::*;
use serde::Deserialize;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name)
}
fn read_fixture(name: &str) -> Vec<u8> {
    fs::read(fixture(name)).unwrap_or_else(|e| panic!("cannot read {name}: {e}"))
}

#[derive(Debug, Deserialize)]
struct ValidEntry {
    file: String,
    data_file: String,
    data_len: usize,
    base_addr: u32,
    raw_min_addr: u32,
    raw_max_addr: u32,
    raw_bytes: usize,
    pages: usize,
    crc32: u32,
    first_word: u32,
    ota_ver: u16,
    ota_chip_tag: u16,
    ota_max_kb: u16,
}

#[derive(Debug, Deserialize)]
struct InvalidEntry {
    file: String,
    error: String,
}

#[derive(Debug, Deserialize)]
struct Manifest {
    valid: Vec<ValidEntry>,
    invalid: Vec<InvalidEntry>,
}

fn manifest() -> Manifest {
    serde_json::from_slice(&read_fixture("firmware_goldens.json"))
        .expect("firmware_goldens.json must deserialize")
}

// ---------------------------------------------------------------------------
// golden valid / invalid fixtures
// ---------------------------------------------------------------------------

#[test]
fn valid_firmware_goldens_match_python() {
    let m = manifest();
    assert!(m.valid.len() >= 6);
    for e in &m.valid {
        let path = fixture(&e.file);
        let fw = parse_intel_hex(&path).unwrap_or_else(|err| panic!("{}: {err}", e.file));
        assert_eq!(fw.path, path.to_string_lossy(), "{} path", e.file);
        assert_eq!(fw.name, e.file, "{} name", e.file);
        assert_eq!(fw.base_addr, e.base_addr, "{} base_addr", e.file);
        assert_eq!(
            fw.base_addr, FW_TARGET_BASE,
            "{} effective target base",
            e.file
        );
        assert_eq!(fw.raw_min_addr, e.raw_min_addr, "{} raw_min_addr", e.file);
        assert_eq!(fw.raw_max_addr, e.raw_max_addr, "{} raw_max_addr", e.file);
        assert_eq!(fw.raw_bytes, e.raw_bytes, "{} raw_bytes", e.file);
        assert_eq!(fw.pages, e.pages, "{} pages", e.file);
        assert_eq!(fw.crc32, e.crc32, "{} crc32", e.file);
        assert_eq!(fw.first_word, e.first_word, "{} first_word", e.file);
        assert_eq!(fw.ota_ver, e.ota_ver, "{} ota_ver", e.file);
        assert_eq!(fw.ota_chip_tag, e.ota_chip_tag, "{} ota_chip_tag", e.file);
        assert_eq!(fw.ota_max_kb, e.ota_max_kb, "{} ota_max_kb", e.file);

        let expected = read_fixture(&e.data_file);
        assert_eq!(expected.len(), e.data_len);
        assert_eq!(
            fw.data, expected,
            "{} padded image differs from Python",
            e.file
        );
        assert_eq!(fw.data.len(), e.data_len, "{} data_len", e.file);
        assert_eq!(
            fw.crc32,
            crc32fast::hash(&fw.data),
            "{} crc32 of data",
            e.file
        );
        assert_eq!(fw.data.len() % FW_ALIGN_BYTES, 0, "{} 256B aligned", e.file);
        assert!(fw.data.len() >= FW_MIN_BYTES);
        assert!(fw.data.len() <= FW_MAX_BYTES);
        assert_eq!(fw.pages, (fw.data.len() + FW_PAGE_SIZE - 1) / FW_PAGE_SIZE);
        assert_eq!(fw.first_word & 0x7F, 0x6F, "{} first word JAL", e.file);
        assert!(fw.ota_ver >= 1);
        assert_eq!(fw.ota_chip_tag, OTA_MARKER_CHIP_TAG);
        assert_eq!(fw.ota_max_kb, OTA_MARKER_MAX_KB);
    }
}

#[test]
fn invalid_firmware_fixtures_match_python_error_texts() {
    let m = manifest();
    assert!(m.invalid.len() >= 15);
    let mut bad = Vec::new();
    for e in &m.invalid {
        match parse_intel_hex(fixture(&e.file)) {
            Ok(fw) => bad.push(format!(
                "{}: unexpectedly parsed ({} bytes)",
                e.file,
                fw.data.len()
            )),
            Err(err) => {
                let text = err.to_string();
                if text != e.error {
                    bad.push(format!("{}: got {text:?}, expected {:?}", e.file, e.error));
                }
                if let FirmwareError::Invalid(msg) = &err {
                    if *msg != e.error {
                        bad.push(format!("{}: Invalid(msg) differs from Display", e.file));
                    }
                } else {
                    bad.push(format!("{}: wrong error variant {err:?}", e.file));
                }
            }
        }
    }
    assert!(
        bad.is_empty(),
        "invalid fixture mismatches:\n{}",
        bad.join("\n")
    );
}

#[test]
fn valid_zero_base_uses_effective_target_base() {
    let m = manifest();
    for name in [
        "firmware_valid_zero_segment.hex",
        "firmware_valid_zero_plain.hex",
    ] {
        let e = m.valid.iter().find(|e| e.file == name).unwrap();
        assert_eq!(e.raw_min_addr, 0, "{name} raw_min_addr");
        assert!(e.raw_max_addr <= 0x10000, "{name} raw_max_addr");
        assert_eq!(
            e.base_addr, 0x0800_0000,
            "{name} base_addr is effective target base"
        );
        let fw = parse_intel_hex(fixture(name)).unwrap();
        assert_eq!(fw.base_addr, FW_TARGET_BASE);
        assert_eq!(fw.raw_min_addr, 0);
    }
}

#[test]
fn max_64k_and_sparse_fixtures_cover_padding_and_pages() {
    let m = manifest();
    let max64 = m
        .valid
        .iter()
        .find(|e| e.file == "firmware_valid_max_64k.hex")
        .unwrap();
    assert_eq!(max64.data_len, 65536);
    assert_eq!(max64.pages, 16);
    assert_eq!(max64.raw_bytes, 65536);
    assert_eq!(max64.ota_ver, 3); // marker lives in the last 20 bytes of the image
    assert_eq!(max64.ota_max_kb, 64);

    let sparse = m
        .valid
        .iter()
        .find(|e| e.file == "firmware_valid_sparse.hex")
        .unwrap();
    assert_eq!(sparse.pages, 3);
    assert_eq!(sparse.data_len, 0x2400);
    let fw = parse_intel_hex(fixture(&sparse.file)).unwrap();
    // bytes between 512 and 0x1000 were not supplied -> 0xFF fill
    assert!(fw.data[512..0x1000].iter().all(|&b| b == 0xFF));
    assert!(!fw.data[0x1000..].iter().all(|&b| b == 0xFF));

    let min4 = m
        .valid
        .iter()
        .find(|e| e.file == "firmware_valid_min_4k.hex")
        .unwrap();
    assert_eq!(min4.data_len, 4096);
    assert_eq!(min4.pages, 1);

    let plain = m
        .valid
        .iter()
        .find(|e| e.file == "firmware_valid_zero_plain.hex")
        .unwrap();
    assert_eq!(plain.raw_bytes, 5000);
    assert_eq!(plain.data_len, 5120); // 5000 rounded up to a 256 B boundary
    assert_eq!(plain.pages, 2);
}

// ---------------------------------------------------------------------------
// find_ota_marker
// ---------------------------------------------------------------------------

fn marker(ver: u16, chip: u16, kb: u16, flags: u16, bad_crc: bool) -> [u8; 20] {
    let mut b = [0u8; 20];
    b[..8].copy_from_slice(b"O1C_OTA1");
    b[8..10].copy_from_slice(&ver.to_le_bytes());
    b[10..12].copy_from_slice(&chip.to_le_bytes());
    b[12..14].copy_from_slice(&kb.to_le_bytes());
    b[14..16].copy_from_slice(&flags.to_le_bytes());
    let mut crc = crc32fast::hash(&b[..16]);
    if bad_crc {
        crc ^= 1;
    }
    b[16..20].copy_from_slice(&crc.to_le_bytes());
    b
}

#[test]
fn find_ota_marker_accepts_valid_marker_at_any_offset() {
    for (off, ver) in [(0usize, 1u16), (17, 2), (100, 0x1234), (511, 65535)] {
        let mut data = vec![0xA5u8; 600];
        data[off..off + 20].copy_from_slice(&marker(ver, 0x0307, 64, 0x55AA, false));
        assert_eq!(
            find_ota_marker(&data).unwrap(),
            (ver, 0x0307, 64),
            "offset {off}"
        );
    }
    // exactly 20 bytes of valid marker is enough
    let only = marker(1, 0x0307, 64, 0, false);
    assert_eq!(find_ota_marker(&only).unwrap(), (1, 0x0307, 64));
}

#[test]
fn find_ota_marker_skips_bad_crc_candidates_and_finds_next() {
    let mut data = vec![0u8; 128];
    data[10..30].copy_from_slice(&marker(7, 0x0307, 64, 0, true)); // bad CRC, valid fields
    data[60..80].copy_from_slice(&marker(3, 0x0307, 64, 0, false));
    assert_eq!(find_ota_marker(&data).unwrap(), (3, 0x0307, 64));

    // overlapping candidate: a bogus magic one byte before the real one
    let mut ov = vec![0u8; 64];
    ov[20..28].copy_from_slice(b"O1C_OTA1");
    ov[21..41].copy_from_slice(&marker(9, 0x0307, 64, 0, false));
    assert_eq!(find_ota_marker(&ov).unwrap(), (9, 0x0307, 64));
}

#[test]
fn find_ota_marker_reports_field_errors_from_valid_crc_marker() {
    let cases: &[(u16, u16, u16, &str)] = &[
        (0, 0x0307, 64, "固件 OTA 标记版本无效：0"),
        (
            1,
            0x0306,
            64,
            "芯片代号不匹配：0x0306（需要 0x0307 CH32V307）",
        ),
        (1, 0x0307, 32, "固件分区上限不匹配：32 KB（需要 64 KB）"),
    ];
    for &(ver, chip, kb, expect) in cases {
        let data = marker(ver, chip, kb, 0, false);
        let err = find_ota_marker(&data).unwrap_err();
        assert_eq!(err.to_string(), expect);
    }
}

#[test]
fn find_ota_marker_missing_and_truncated() {
    let missing = "固件缺少有效的 O1C_OTA1 合法性标记！该文件可能是旧版固件、未包含 fw_update.c 或非本机固件，已禁止下发以防变砖/循环重启。";
    assert_eq!(find_ota_marker(&[]).unwrap_err().to_string(), missing);
    assert_eq!(
        find_ota_marker(b"no marker here").unwrap_err().to_string(),
        missing
    );
    // magic with < 20 bytes remaining -> stop scanning, missing-marker error
    let mut d = vec![0u8; 30];
    d[20..28].copy_from_slice(b"O1C_OTA1");
    assert_eq!(find_ota_marker(&d).unwrap_err().to_string(), missing);
    // valid marker but bad CRC is not accepted
    assert_eq!(
        find_ota_marker(&marker(1, 0x0307, 64, 0, true))
            .unwrap_err()
            .to_string(),
        missing
    );
}

// ---------------------------------------------------------------------------
// parse_intel_hex_str / syntax edges
// ---------------------------------------------------------------------------

fn record(addr16: u16, rectype: u8, data: &[u8]) -> String {
    let mut body = vec![data.len() as u8, (addr16 >> 8) as u8, addr16 as u8, rectype];
    body.extend_from_slice(data);
    let sum = body.iter().fold(0u8, |a, &b| a.wrapping_add(b));
    body.push(0u8.wrapping_sub(sum));
    let mut s = String::from(":");
    for b in body {
        s += &format!("{b:02X}");
    }
    s
}

fn test_image(size: usize, marker_at: usize) -> Vec<u8> {
    let mut img = vec![0xAAu8; size];
    img[..4].copy_from_slice(&0x0000_006Fu32.to_le_bytes());
    img[marker_at..marker_at + 20].copy_from_slice(&marker(5, 0x0307, 64, 0x1234, false));
    img
}

fn make_hex(base: u32, data: &[u8]) -> String {
    let mut s = String::new();
    let mut cur_upper: Option<u16> = None;
    let mut pos = 0usize;
    while pos < data.len() {
        let addr = base + pos as u32;
        let upper = (addr >> 16) as u16;
        if cur_upper != Some(upper) {
            s += &record(0, 0x04, &upper.to_be_bytes());
            s += "\n";
            cur_upper = Some(upper);
        }
        let n = 16.min(data.len() - pos);
        s += &record((addr & 0xFFFF) as u16, 0x00, &data[pos..pos + n]);
        s += "\n";
        pos += n;
    }
    s += &record(0, 0x01, &[]);
    s += "\n";
    s
}

#[test]
fn parse_intel_hex_str_matches_file_golden() {
    let m = manifest();
    let e = &m.valid[0];
    let text = fs::read_to_string(fixture(&e.file)).unwrap();
    let fw = parse_intel_hex_str(&text).unwrap();
    assert_eq!(fw.path, "");
    assert_eq!(fw.name, "");
    assert_eq!(fw.data, read_fixture(&e.data_file));
    assert_eq!(fw.crc32, e.crc32);
    assert_eq!(fw.ota_ver, e.ota_ver);
    assert_eq!(fw.base_addr, FW_TARGET_BASE);
    assert_eq!(fw.pages, e.pages);
    assert_eq!(fw.raw_min_addr, e.raw_min_addr);
    assert_eq!(fw.raw_max_addr, e.raw_max_addr);
    assert_eq!(fw.raw_bytes, e.raw_bytes);

    // Empty text is missing EOF; a lone EOF line is "no data".
    assert_eq!(
        parse_intel_hex_str("").unwrap_err().to_string(),
        "HEX 文件缺少 EOF 结束记录 (:00000001FF)"
    );
    assert_eq!(
        parse_intel_hex_str(":00000001FF\n")
            .unwrap_err()
            .to_string(),
        "HEX 文件不包含任何固件数据"
    );
}

#[test]
fn parse_intel_hex_str_tolerates_crlf_blank_lines_and_lowercase_hex() {
    let img = test_image(4096, 0x500);
    let hex = make_hex(0x08000000, &img);
    let expected = parse_intel_hex_str(&hex).unwrap();
    assert_eq!(expected.data, img);
    assert_eq!(expected.raw_bytes, 4096);
    assert_eq!(expected.pages, 1);
    assert_eq!(expected.ota_ver, 5);
    assert_eq!(expected.ota_chip_tag, 0x0307);
    assert_eq!(expected.ota_max_kb, 64);
    assert_eq!(expected.crc32, crc32fast::hash(&img));

    // \r\n line endings + blank leading/trailing lines
    let crlf = format!("\r\n\r\n{}\r\n\r\n", hex.trim().replace('\n', "\r\n"));
    let got = parse_intel_hex_str(&crlf).unwrap();
    assert_eq!(got, expected);

    // classic Mac \r-only newlines (Python universal newlines)
    let cr_only = hex.replace('\n', "\r");
    assert_eq!(parse_intel_hex_str(&cr_only).unwrap(), expected);

    // lower-case hexadecimal digits are accepted (bytes.fromhex is case-insensitive)
    let lower = hex.to_ascii_lowercase();
    assert_eq!(parse_intel_hex_str(&lower).unwrap(), expected);

    // surrounding whitespace on each line is stripped
    let spaced: String = hex.lines().map(|l| format!("  {l}  \n")).collect();
    assert_eq!(parse_intel_hex_str(&spaced).unwrap(), expected);
}

#[test]
fn ignores_start_records_duplicates_and_content_after_eof() {
    let img = test_image(4096, 0x500);
    let hex = make_hex(0x08000000, &img);
    let expected = parse_intel_hex_str(&hex).unwrap();
    let eof_line = record(0, 0x01, &[]);
    let insert_at = hex.rfind(&eof_line).unwrap();

    let mut with_extras = hex.clone();
    let extras = format!(
        "{}\n{}\n{}\n{}\n",
        record(0, 0x03, &[0, 0, 0, 0]),
        record(0, 0x05, &0x0800_0000u32.to_be_bytes()),
        // bogus write at offset 0x64 then the correct bytes again: last write must win
        record(0x64, 0x00, &[0u8; 16]),
        record(0x64, 0x00, &img[0x64..0x74]),
    );
    with_extras.insert_str(insert_at, &extras);
    let got = parse_intel_hex_str(&with_extras).unwrap();
    assert_eq!(got.data, img);
    assert_eq!(got.crc32, expected.crc32);

    // trailing junk after the EOF record is ignored (parse breaks at EOF, like Python)
    let mut trailing = hex.clone();
    trailing.push_str("this is not a hex record\n:also junk\n");
    assert_eq!(parse_intel_hex_str(&trailing).unwrap().data, img);
}

#[test]
fn checksum_and_record_validation_for_constructed_text() {
    let img = test_image(4096, 0x500);
    let hex = make_hex(0x08000000, &img);
    let eof_line = record(0, 0x01, &[]);
    let insert_at = hex.rfind(&eof_line).unwrap();

    // bad checksum: change the last hex pair of the first data record
    let mut lines: Vec<String> = hex.lines().map(str::to_string).collect();
    let data_line = lines
        .iter()
        .position(|l| l.len() >= 11 && &l[7..9] == "00")
        .unwrap();
    let last = lines[data_line].pop().unwrap();
    let flipped = format!("{:X}", (last.to_digit(16).unwrap() as u8) ^ 0x1);
    lines[data_line].push_str(&flipped);
    let err = parse_intel_hex_str(&lines.join("\n"))
        .unwrap_err()
        .to_string();
    assert!(err.ends_with("行校验和错误"), "got {err}");

    // unsupported record type
    let mut with_bad_type = hex.clone();
    with_bad_type.insert_str(insert_at, &format!("{}\n", record(0, 0x06, &[0])));
    let err = parse_intel_hex_str(&with_bad_type).unwrap_err().to_string();
    assert!(err.contains("不支持的记录类型 0x06"), "got {err}");

    // non-colon line, short line, invalid hex, wrong byte count, wrong ext length
    let cases: &[(&str, &str)] = &[
        ("garbage", "缺少 ':'"),
        (":00\n", "长度异常"),
        (":G0000001FF\n", "非法十六进制字符"),
    ];
    for (bad_line, needle) in cases {
        let mut t = hex.clone();
        t.insert_str(insert_at, &format!("{bad_line}\n"));
        let err = parse_intel_hex_str(&t).unwrap_err().to_string();
        assert!(err.contains(needle), "{bad_line:?} -> {err}");
    }

    // declared byte count 2 but only 1 data byte supplied ("data length mismatch")
    let mut body = vec![2u8, 0, 0, 0, 1];
    let sum = body.iter().fold(0u8, |a, &b| a.wrapping_add(b));
    body.push(0u8.wrapping_sub(sum));
    let bad_line = format!(
        ":{}",
        body.iter().map(|b| format!("{b:02X}")).collect::<String>()
    );
    let mut t = hex.clone();
    t.insert_str(insert_at, &format!("{bad_line}\n"));
    let err = parse_intel_hex_str(&t).unwrap_err().to_string();
    assert!(err.contains("数据长度与声明不符"), "got {err}");

    // type 04 and type 02 records with the wrong payload length
    for (rec, needle) in [
        (record(0, 0x04, &[0]), "扩展线性地址记录长度错误"),
        (record(0, 0x02, &[0]), "扩展段地址记录长度错误"),
    ] {
        let mut t = hex.clone();
        t.insert_str(insert_at, &format!("{rec}\n"));
        let err = parse_intel_hex_str(&t).unwrap_err().to_string();
        assert!(err.contains(needle), "got {err}");
    }
}

#[test]
fn missing_file_and_directory_are_not_found() {
    let missing = fixture("firmware_this_file_does_not_exist_12345.hex");
    match parse_intel_hex(&missing) {
        Err(FirmwareError::NotFound(p)) => assert_eq!(p, missing.to_string_lossy()),
        other => panic!("expected NotFound, got {other:?}"),
    }
    // Python checks os.path.isfile(path): a directory is not a file -> FileNotFoundError
    match parse_intel_hex(fixture("")) {
        Err(FirmwareError::NotFound(_)) => {}
        other => panic!("expected NotFound for a directory, got {other:?}"),
    }
    assert_eq!(
        FirmwareError::NotFound("/x/y.hex".into()).to_string(),
        "找不到固件文件：/x/y.hex"
    );
    let _: &dyn std::error::Error = &FirmwareError::Invalid("x".into());
}

#[test]
fn firmware_constants_match_python_reference() {
    assert_eq!(FW_TARGET_BASE, 0x0800_0000);
    assert_eq!(FW_MAX_BYTES, 65536);
    assert_eq!(FW_MIN_BYTES, 4096);
    assert_eq!(FW_PAGE_SIZE, 4096);
    assert_eq!(FW_ALIGN_BYTES, 256);
    assert_eq!(OTA_MARKER_MAGIC, b"O1C_OTA1");
    assert_eq!(OTA_MARKER_SIZE, 20);
    assert_eq!(OTA_MARKER_CHIP_TAG, 0x0307);
    assert_eq!(OTA_MARKER_MAX_KB, 64);
}

#[test]
fn invalid_utf8_bytes_are_ignored_like_python_errors_ignore() {
    let img = test_image(4096, 0x500);
    let hex = make_hex(0x08000000, &img);
    // Insert an invalid UTF-8 byte inside a comment-like (invalid) line before EOF:
    // Python decodes with errors="ignore" and then fails on the line contents.
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("firmware_bad_utf8.hex");
    let mut bytes = hex.into_bytes();
    let pos = bytes.iter().position(|&b| b == b'\n').unwrap() + 1;
    bytes.splice(pos..pos, [0xFFu8, 0xFE, b'\n']);
    fs::write(&p, &bytes).unwrap();
    // Invalid bytes are dropped (errors="ignore"), leaving an empty line that is skipped.
    let fw = parse_intel_hex(&p).unwrap();
    assert_eq!(fw.data, test_image(4096, 0x500));

    // A valid file with an invalid byte only at the end (after EOF) still parses.
    let valid = make_hex(0x08000000, &test_image(4096, 0x500));
    let mut bytes = valid.into_bytes();
    bytes.extend_from_slice(&[0xFF, 0xFE, b'\n']);
    let p2 = dir.path().join("firmware_trailing_bad_utf8.hex");
    fs::write(&p2, &bytes).unwrap();
    let fw = parse_intel_hex(&p2).unwrap();
    assert_eq!(fw.data, test_image(4096, 0x500));
}