#!/usr/bin/env python3
"""Regenerate firmware Intel HEX golden fixtures from hex_firmware.py.

Run with any Python 3 (no Pillow required):
  python tests/fixtures/firmware_generate_goldens.py
"""
from __future__ import annotations

import json
import struct
import sys
import zlib
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
sys.path.insert(0, str(ROOT))
import hex_firmware as hf  # noqa: E402


def hex_rec(addr16: int, rectype: int, data: bytes) -> str:
    data = bytes(data)
    body = bytes([len(data), (addr16 >> 8) & 0xFF, addr16 & 0xFF, rectype]) + data
    chk = (-sum(body)) & 0xFF
    return ":" + (body + bytes([chk])).hex().upper()


def lines_linear(ranges, chunk=16, start_linear=None, start_segment=None):
    lines = []
    cur_upper = None
    for addr0, data in ranges:
        pos = 0
        while pos < len(data):
            addr = addr0 + pos
            upper = addr >> 16
            if upper != cur_upper:
                lines.append(hex_rec(0, 0x04, struct.pack(">H", upper)))
                cur_upper = upper
            low = addr & 0xFFFF
            n = min(chunk, len(data) - pos)
            lines.append(hex_rec(low, 0x00, data[pos:pos + n]))
            pos += n
    if start_segment is not None:
        lines.append(hex_rec(0, 0x03, struct.pack(">H", 0) + struct.pack(">H", 0x100)))
    if start_linear is not None:
        lines.append(hex_rec(0, 0x05, struct.pack(">I", start_linear)))
    lines.append(hex_rec(0, 0x01, b""))
    return lines


def lines_segment(addr0, data, chunk=16):
    lines = []
    cur_seg = None
    pos = 0
    while pos < len(data):
        addr = addr0 + pos
        seg = addr >> 4
        if seg != cur_seg:
            lines.append(hex_rec(0, 0x02, struct.pack(">H", seg)))
            cur_seg = seg
        low = addr & 0xF
        n = min(chunk, len(data) - pos)
        lines.append(hex_rec(low, 0x00, data[pos:pos + n]))
        pos += n
    lines.append(hex_rec(0, 0x01, b""))
    return lines


def marker_bytes(ver=2, chip=0x0307, kb=64, flags=0, bad_crc=False):
    head = b"O1C_OTA1" + struct.pack("<HHHH", ver, chip, kb, flags)
    crc = zlib.crc32(head) & 0xFFFFFFFF
    if bad_crc:
        crc ^= 0x12345678
    return head + struct.pack("<I", crc)


def fw_image(size=6000, *, marker_at=0x100, ver=2, chip=0x0307, kb=64, flags=0,
             first=0x0000006F, seed=1, with_marker=True, bad_crc=False, decoy=False):
    data = bytearray(size)
    for i in range(size):
        data[i] = (i * 37 + (i // 251) * 11 + seed * 101) & 0xFF
    data[0:4] = struct.pack("<I", first)
    if decoy:
        data[0x40:0x48] = b"O1C_OTA1"   # bogus marker: CRC won't match, scan continues
    if with_marker:
        data[marker_at:marker_at + 20] = marker_bytes(ver, chip, kb, flags, bad_crc=bad_crc)
    return bytes(data)


def write_doc(name, lines):
    (HERE / name).write_text("\n".join(lines) + "\n", encoding="ascii")


def main():
    valid = []
    invalid = []

    def add_valid(name, text):
        (HERE / name).write_text(text, encoding="ascii")
        fw = hf.parse_intel_hex(str(HERE / name))
        binname = name[:-4] + ".bin"
        (HERE / binname).write_bytes(fw.data)
        entry = {k: getattr(fw, k) for k in (
            "name", "base_addr", "raw_min_addr", "raw_max_addr", "raw_bytes", "pages",
            "crc32", "first_word", "ota_ver", "ota_chip_tag", "ota_max_kb") if k != "name"}
        entry.update({"file": name, "data_file": binname, "data_len": len(fw.data),
                      "data_sha256": __import__("hashlib").sha256(fw.data).hexdigest()})
        valid.append(entry)
        print("valid", name, "len", len(fw.data), "pages", fw.pages, "crc", hex(fw.crc32),
              "raw", hex(fw.raw_min_addr), hex(fw.raw_max_addr), "ver", fw.ota_ver)

    def add_invalid(name, text):
        (HERE / name).write_text(text, encoding="ascii")
        try:
            hf.parse_intel_hex(str(HERE / name))
            raise AssertionError("fixture unexpectedly parsed: " + name)
        except Exception as exc:  # noqa: BLE001
            msg = str(exc)
        invalid.append({"file": name, "error": msg})
        print("invalid", name, "=>", msg[:90].replace("\n", " "))

    # ---------------- valid fixtures ----------------
    d6000 = fw_image(6000, ver=2, decoy=True)
    add_valid("firmware_valid_linear.hex",
              "\n".join(lines_linear([(0x08000000, d6000)], start_linear=0x08000000)) + "\n")

    d6000z = fw_image(6000, ver=2, seed=3)
    add_valid("firmware_valid_zero_segment.hex",
              "\n".join(lines_segment(0, d6000z)) + "\n")

    d5000z = fw_image(5000, ver=1, seed=4)
    add_valid("firmware_valid_zero_plain.hex",
              "\n".join(lines_linear([(0, d5000z)])) + "\n")

    d4096 = fw_image(4096, ver=1, marker_at=0x800, seed=5)
    add_valid("firmware_valid_min_4k.hex",
              "\n".join(lines_linear([(0x08000000, d4096)])) + "\n")

    d64k = fw_image(65536, ver=3, marker_at=0xFFEC, seed=6)
    assert len(d64k) == 65536
    add_valid("firmware_valid_max_64k.hex",
              "\n".join(lines_linear([(0x08000000, d64k)], chunk=32)) + "\n")

    # sparse: first 512 bytes, then 0x1000..0x2400; gaps become 0xFF in the padded image
    sp = bytearray(fw_image(0x2400, marker_at=0x1024, ver=2, seed=7))
    ranges = [(0x08000000, bytes(sp[:512])), (0x08001000, bytes(sp[0x1000:]))]
    add_valid("firmware_valid_sparse.hex",
              "\n".join(lines_linear(ranges)) + "\n")

    # duplicates (later record must win) + ignored type 03/05 + junk after EOF
    dd = fw_image(6000, ver=2, seed=8)
    lines = lines_linear([(0x08000000, dd[:32])], start_linear=None)
    lines = lines[:-1]  # drop EOF for now
    # bogus duplicate of the 16 bytes at offset 32, written before the good data
    lines.append(hex_rec(0x0820, 0x00, bytes([0xEE]) * 16))
    lines += lines_linear([(0x08000020, dd[32:])], start_linear=None, start_segment=0)
    lines.append(hex_rec(0, 0x05, struct.pack(">I", 0x08000000)))
    lines.append(hex_rec(0, 0x01, b""))
    lines.append(":bad trailing junk after EOF is ignored")
    lines.append("definitely not a hex record")
    add_valid("firmware_valid_dupes_ignored.hex", "\n".join(lines) + "\n")

    # ---------------- invalid fixtures ----------------
    base = fw_image(4096, ver=2, seed=11)
    good = lines_linear([(0x08000000, base)])
    txt = "\n".join(good) + "\n"

    bad = "\n".join([good[0][1:]] + good[1:]) + "\n"  # first line loses ':'
    add_invalid("firmware_err_missing_colon.hex", bad)

    def inject(line):
        # Invalid records must come BEFORE the EOF record (parsing stops at EOF).
        return "\n".join(good[:-1] + [line, good[-1]]) + "\n"

    add_invalid("firmware_err_line_length.hex", inject(":000"))
    add_invalid("firmware_err_bad_hex.hex", inject(":ZZ000001FF"))

    # byte count 2 but only one data byte (checksum happens to be right)
    body = bytes([2, 0, 0, 0, 0x01])
    add_invalid("firmware_err_data_length.hex",
                inject(":" + body.hex().upper() + f"{(-sum(body)) & 0xFF:02X}"))

    # flip the last checksum character of a data record
    badchk = list(good)
    last = badchk[2]
    badchk[2] = last[:-2] + f"{(int(last[-2:], 16) ^ 0x01):02X}"
    add_invalid("firmware_err_checksum.hex", "\n".join(badchk) + "\n")

    add_invalid("firmware_err_unsupported_type.hex", inject(hex_rec(0, 0x06, b"\x00")))
    add_invalid("firmware_err_ext_linear_len.hex", inject(hex_rec(0, 0x04, b"\x00")))
    add_invalid("firmware_err_ext_segment_len.hex", inject(hex_rec(0, 0x02, b"\x00")))
    add_invalid("firmware_err_no_eof.hex", "\n".join(good[:-1]) + "\n")
    add_invalid("firmware_err_empty.hex", hex_rec(0, 0x01, b"") + "\n")

    oh = bytearray(fw_image(32, with_marker=False, seed=12))
    oh[0:4] = struct.pack("<I", 0x0000006F)
    add_invalid("firmware_err_out_of_range_high.hex",
                "\n".join(lines_linear([(0x0800FFF0, bytes(oh))])) + "\n")
    add_invalid("firmware_err_out_of_range_low.hex",
                "\n".join(lines_linear([(0x0000FFF0, bytes(oh))])) + "\n")
    # both low and high regions populated -> range spans the gap
    mix = "\n".join(lines_linear([(0x00000000, fw_image(64, with_marker=False, seed=13)),
                                   (0x08000000, fw_image(64, with_marker=False, seed=14))])) + "\n"
    add_invalid("firmware_err_mixed_range.hex", mix)

    add_invalid("firmware_err_bad_first_word.hex",
                "\n".join(lines_linear([(0x08000000, fw_image(4096, first=0x12345678, seed=15))])) + "\n")
    add_invalid("firmware_err_missing_marker.hex",
                "\n".join(lines_linear([(0x08000000, fw_image(4096, with_marker=False, seed=16))])) + "\n")
    add_invalid("firmware_err_marker_bad_crc.hex",
                "\n".join(lines_linear([(0x08000000, fw_image(4096, bad_crc=True, seed=17))])) + "\n")
    add_invalid("firmware_err_marker_bad_version.hex",
                "\n".join(lines_linear([(0x08000000, fw_image(4096, ver=0, seed=18))])) + "\n")
    add_invalid("firmware_err_marker_bad_chip.hex",
                "\n".join(lines_linear([(0x08000000, fw_image(4096, chip=0x0306, seed=19))])) + "\n")
    add_invalid("firmware_err_marker_bad_max_kb.hex",
                "\n".join(lines_linear([(0x08000000, fw_image(4096, kb=32, seed=20))])) + "\n")

    tm = bytearray(fw_image(4096, with_marker=False, seed=21))
    tm[-8:] = b"O1C_OTA1"  # marker magic but < 20 bytes remain
    add_invalid("firmware_err_truncated_marker.hex",
                "\n".join(lines_linear([(0x08000000, bytes(tm))])) + "\n")

    manifest = {"valid": valid, "invalid": invalid}
    (HERE / "firmware_goldens.json").write_text(
        json.dumps(manifest, indent=1, ensure_ascii=False), encoding="utf-8")
    print("wrote", len(valid), "valid,", len(invalid), "invalid")


if __name__ == "__main__":
    main()