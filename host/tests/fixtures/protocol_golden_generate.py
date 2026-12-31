#!/usr/bin/env python3
"""Regenerate protocol_golden.json by EXECUTING vendor_hid_protocol.py.

Run from anywhere with:

    python tests/fixtures/protocol_golden_generate.py

The Rust golden test only reads the JSON; it never invokes Python. Keeping the
generator beside the fixture makes every expected value reproducible from the
original Python implementation. The generator needs only the standard library
(no PySide6 / Pillow).
"""
from __future__ import annotations

import hashlib
import json
import math
import struct
import sys
import ast
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
if str(ROOT) not in sys.path:
    sys.path.insert(0, str(ROOT))

import vendor_hid_protocol as v

OUT = HERE / "protocol_golden.json"
SOURCE = ROOT / "vendor_hid_protocol.py"

# o1c_studio.lookup_key_bind / usage_to_text are pure top-level functions, but
# importing the module pulls in PySide6 and ui_widgets. Extract and execute
# exactly those function definitions from the original source instead, so the
# generator still needs only the standard library.
STUDIO_SOURCE = ROOT / "o1c_studio.py"
_studio_tree = ast.parse(STUDIO_SOURCE.read_text(encoding="utf-8"))
_keycode_defs = [
    node
    for node in _studio_tree.body
    if isinstance(node, ast.FunctionDef) and node.name in ("lookup_key_bind", "usage_to_text")
]
assert [n.name for n in _keycode_defs] == ["lookup_key_bind", "usage_to_text"], [
    n.name for n in _keycode_defs
]
_future = ast.ImportFrom(module="__future__", names=[ast.alias(name="annotations")], level=0)
_keycode_module = ast.fix_missing_locations(
    ast.Module(body=[_future] + _keycode_defs, type_ignores=[])
)
_keycode_ns = {"vhp": v}
exec(compile(_keycode_module, str(STUDIO_SOURCE), "exec"), _keycode_ns)
usage_to_text = _keycode_ns["usage_to_text"]
lookup_key_bind = _keycode_ns["lookup_key_bind"]


def hx(data) -> str:
    return bytes(data).hex()


def f64_bits(x: float) -> int:
    return struct.unpack("<Q", struct.pack("<d", float(x)))[0]


# ---------------------------------------------------------------------------
# CRC-16 / CCITT-FALSE
# ---------------------------------------------------------------------------
crc_cases = []
for name, data, init in [
    ("standard_123456789", b"123456789", 0xFFFF),
    ("empty", b"", 0xFFFF),
    ("single_A", b"A", 0xFFFF),
    ("sequential_0_63", bytes(range(64)), 0xFFFF),
    ("custom_init_0", b"123456789", 0x0000),
    ("custom_init_1234", b"MD frame crc seed", 0x1234),
    ("telemetry_prefix", bytes([0x4F, 0x55, 0x06, 0x01]) + bytes(range(10)), 0xFFFF),
]:
    crc_cases.append(
        {
            "name": name,
            "data": hx(data),
            "init": init,
            "value": v.crc16_ccitt_false(data, init),
        }
    )

# ---------------------------------------------------------------------------
# Legacy AA 55 Vendor OUT frames
# ---------------------------------------------------------------------------
vendor_out = {
    "threshold": [
        {"cmd": c, "value": val, "hex": hx(v.build_vendor_out_threshold(c, val))}
        for c, val in [
            (0x00, 0x0000),
            (0x00, 0xFFFF),
            (0x01, 0x1234),
            (0x10, 0x0001),
            (0x11, 0x7FFF),
            (0x15, 0x8000),
            (0x16, 0xABCD),
            (0x20, 0x0102),
            (0x30, 0x001A),
            (0x33, 0xFFFE),
            (0x40, 0x0000),
            (0x41, 0x0100),
            (0xFF, 0xFFFF),
        ]
    ],
    "slot_usage": [
        {"cmd": c, "usage": u, "hex": hx(v.build_vendor_out_slot_usage(c, u))}
        for c, u in [
            (0x30, 0x1A),
            (0x31, 0x00),
            (0x32, 0xFF),
            (0x33, 0x29),
            (0x30, 0xE9),
            (0x33, 0xA5),
        ]
    ],
    "rt_switch": [
        {"on": on, "hex": hx(v.build_vendor_out_rt_switch(on))} for on in (True, False)
    ],
    "commit_flash": {"hex": hx(v.build_vendor_out_commit_flash())},
    "request_params": {"hex": hx(v.build_vendor_out_request_params())},
    "calib": [
        {"slot": s, "phase": p, "hex": hx(v.build_vendor_out_calib(s, p))}
        for s, p in [
            (0, 0),
            (0, 1),
            (1, 2),
            (2, 3),
            (3, 4),
            (4, 5),
            (0xFF, 0xFF),
            (0x12, 0x34),
        ]
    ],
    "calib_clear_all": {"hex": hx(v.build_vendor_out_calib_clear_all())},
    "report_rate": [
        {"rate_hz": rate, "hex": hx(v.build_vendor_out_report_rate(rate))}
        for rate in [0, 1, 999, 1000, 7999, 8000, 8001, 16000, 0xFFFFFFFF]
    ],
}

# ---------------------------------------------------------------------------
# Full parameter frame list (the Python write_all_params_and_commit ordering)
# ---------------------------------------------------------------------------


def all_params_frames(**kwargs):
    frames = []
    v.write_all_params_and_commit(
        None,
        kwargs["press"],
        kwargs["release"],
        kwargs["rt_on"],
        usage=kwargs.get("usage"),
        rt_sensitivity=kwargs.get("rt_sensitivity"),
        rt_release=kwargs.get("rt_release"),
        rt_press=kwargs.get("rt_press"),
        report_rate_hz=kwargs.get("report_rate_hz"),
        pause_s=0,
        write_fn=frames.append,
    )
    return [hx(f) for f in frames]


def ap_entry(name, **kwargs):
    base = {
        "name": name,
        "press": kwargs["press"],
        "release": kwargs["release"],
        "rt_on": kwargs["rt_on"],
        "usage": kwargs.get("usage"),
        "rt_sensitivity": kwargs.get("rt_sensitivity"),
        "rt_release": kwargs.get("rt_release"),
        "rt_press": kwargs.get("rt_press"),
        "report_rate_hz": kwargs.get("report_rate_hz"),
    }
    try:
        base["frames"] = all_params_frames(**kwargs)
        base["error"] = None
    except Exception as exc:  # noqa: BLE001 - record the exact Python message
        base["frames"] = None
        base["error"] = str(exc)
    return base


P = [2340, 2200, 4095, 100]
R = [1755, 1500, 3000, 50]
U = [0x04, 0x1A, 0x1D, 0x27]
S = [300, 350, 400, 450]
RR = [100, 200, 300, 400]
RP = [500, 600, 700, 800]
all_params = [
    ap_entry("minimal_off", press=P, release=R, rt_on=False),
    ap_entry("minimal_on", press=P, release=R, rt_on=True),
    ap_entry("usage_only", press=P, release=R, rt_on=True, usage=U),
    ap_entry(
        "sensitivity_full",
        press=P,
        release=R,
        rt_on=True,
        usage=U,
        rt_sensitivity=S,
        report_rate_hz=8000,
    ),
    ap_entry(
        "split_full",
        press=P,
        release=R,
        rt_on=True,
        rt_release=RR,
        rt_press=RP,
        report_rate_hz=1000,
    ),
    ap_entry("split_release_only", press=P, release=R, rt_on=False, rt_release=RR),
    ap_entry("split_press_only", press=P, release=R, rt_on=True, rt_press=RP),
    ap_entry("sensitivity_only", press=P, release=R, rt_on=True, rt_sensitivity=S),
    ap_entry("rate_below_7999", press=P, release=R, rt_on=True, report_rate_hz=7999),
    ap_entry("rate_at_8000", press=P, release=R, rt_on=True, report_rate_hz=8000),
    ap_entry("rate_above_8001", press=P, release=R, rt_on=False, report_rate_hz=8001),
    ap_entry("zero_values", press=[0, 0, 0, 0], release=[0, 0, 0, 0], rt_on=False),
    ap_entry(
        "max_values",
        press=[65535, 65535, 65535, 65535],
        release=[65535, 65535, 65535, 65535],
        rt_on=True,
        usage=[255, 255, 255, 255],
        rt_sensitivity=[65535, 65535, 65535, 65535],
        report_rate_hz=0,
    ),
]
all_params.extend(
    [
        ap_entry("err_press_len3", press=[1, 2, 3], release=R, rt_on=False),
        ap_entry("err_release_len3", press=P, release=[1, 2, 3], rt_on=False),
        ap_entry("err_usage_len3", press=P, release=R, rt_on=False, usage=[1, 2, 3]),
        ap_entry(
            "err_sensitivity_len5",
            press=P,
            release=R,
            rt_on=False,
            rt_sensitivity=[1, 2, 3, 4, 5],
        ),
        ap_entry("err_release_len3", press=P, release=R, rt_on=False, rt_release=[1, 2, 3]),
        ap_entry("err_press_len3_rt", press=P, release=R, rt_on=False, rt_press=[1, 2, 3]),
        ap_entry(
            "err_conflict_release",
            press=P,
            release=R,
            rt_on=False,
            rt_sensitivity=S,
            rt_release=RR,
        ),
        ap_entry(
            "err_conflict_press",
            press=P,
            release=R,
            rt_on=False,
            rt_sensitivity=S,
            rt_press=RP,
        ),
        ap_entry(
            "err_press_first",
            press=[1, 2, 3],
            release=R,
            rt_on=False,
            usage=[1, 2, 3],
        ),
    ]
)

pad_cases = [
    {"len": n, "hex": hx(v.pad_vendor_out_to_length(v.build_vendor_out_request_params(), n))}
    for n in (5, 6, 16, 64)
]
pad_error = None
try:
    v.pad_vendor_out_to_length(bytes(65), 64)
except Exception as exc:  # noqa: BLE001
    pad_error = str(exc)
pad_cases.append({"name": "too_long_65_64", "error": pad_error})

# ---------------------------------------------------------------------------
# Telemetry frames (v1..v6, truncation boundaries, leading Report ID zero)
# ---------------------------------------------------------------------------


def base_sensor(ver: int, seed: int = 0) -> bytearray:
    raw = bytearray(64)
    raw[0] = v.VND_IN_MAGIC[0]
    raw[1] = v.VND_IN_MAGIC[1]
    raw[2] = ver
    raw[3] = 0xA6
    struct.pack_into("<I", raw, 4, (0x89ABCDEF ^ (seed * 0x01010101)) & 0xFFFFFFFF)
    struct.pack_into("<I", raw, 8, (0x0000BEEF + seed * 7) & 0xFFFFFFFF)
    struct.pack_into("<H", raw, 12, 1000 + seed)
    raw[14] = 0xFE
    raw[15] = 0xFF
    raw[16:22] = bytes([0x04, 0x06, 0x07, 0x08, 0x1D, 0x27])
    raw[22] = 0x8F
    raw[23] = 0x35
    struct.pack_into("<4h", raw, 24, -1234, 0, 1234, -2)
    for i in range(32, 64):
        raw[i] = (i * 3 + seed * 7 + 1) & 0xFF
    return raw


def set4(raw: bytearray, off: int, values) -> None:
    struct.pack_into("<4H", raw, off, *values)


def sensor_v1(seed: int = 0) -> bytearray:
    raw = base_sensor(1, seed)
    struct.pack_into("<i", raw, 32, -123456789)
    set4(raw, 36, [111, 222, 333, 444])
    return raw


def sensor_v2(seed: int = 0) -> bytearray:
    raw = base_sensor(2, seed)
    struct.pack_into("<i", raw, 32, -123456789)
    set4(raw, 36, [111, 222, 333, 444])
    set4(raw, 44, [2340, 2000, 4095, 1])
    set4(raw, 52, [1755, 1500, 3000, 0])
    raw[60] = 0x01
    struct.pack_into("<H", raw, 62, 777)
    return raw


def sensor_v3(seed: int = 0, rt_flag: int = 0x02) -> bytearray:
    raw = base_sensor(3, seed)
    struct.pack_into("<i", raw, 32, -123456789)
    set4(raw, 36, [111, 222, 333, 444])
    set4(raw, 44, [2340, 2000, 4095, 1])
    set4(raw, 52, [1755, 1500, 3000, 0])
    raw[60] = rt_flag
    struct.pack_into("<H", raw, 62, 777)
    return raw


def sensor_v4(seed: int = 0) -> bytearray:
    raw = base_sensor(4, seed)
    set4(raw, 32, [111, 222, 333, 444])
    set4(raw, 40, [4095, 1, 2048, 1023])
    set4(raw, 48, [2340, 2000, 4095, 1])
    set4(raw, 56, [1755, 1500, 3000, 0])
    return raw


def sensor_v5(seed: int = 0) -> bytearray:
    raw = base_sensor(5, seed)
    # adc_delta @24 is the same byte range as travel_pos for v5/v6.
    set4(raw, 32, [2340, 2000, 4095, 1])
    set4(raw, 40, [1755, 1500, 3000, 0])
    set4(raw, 48, [300, 301, 302, 303])
    set4(raw, 56, [400, 401, 402, 403])
    return raw


def sensor_v6(seed: int = 0) -> bytearray:
    raw = base_sensor(6, seed)
    struct.pack_into("<h", raw, 14, -2)
    set4(raw, 32, [2340, 2000, 4095, 1])
    set4(raw, 40, [1755, 1500, 3000, 0])
    set4(raw, 48, [300, 301, 302, 303])
    set4(raw, 56, [400, 401, 402, 403])
    return raw


def telemetry_case(name: str, frame) -> dict:
    return {
        "name": name,
        "hex": hx(frame),
        "expected": v.parse_vendor_in_report(bytes(frame)),
    }


v5_rt_off = sensor_v5()
v5_rt_off[22] = 0x0A
v5_rt_off[23] = 0x41

v6_bad_magic = sensor_v6()
v6_bad_magic[0] = 0x00
v6_bad_ver0 = sensor_v6()
v6_bad_ver0[2] = 0x00
v6_bad_ver7 = sensor_v6()
v6_bad_ver7[2] = 0x07
v6_bad_ver_high = sensor_v6()
v6_bad_ver_high[2] = 0xFF

telemetry_cases = [
    telemetry_case("v1_len64", sensor_v1()),
    telemetry_case("v1_len44", sensor_v1()[:44]),
    telemetry_case("v1_len43", sensor_v1()[:43]),
    telemetry_case("v1_len36", sensor_v1()[:36]),
    telemetry_case("v2_len64", sensor_v2()),
    telemetry_case("v2_len63", sensor_v2()[:63]),
    telemetry_case("v2_len44", sensor_v2()[:44]),
    telemetry_case("v2_len43", sensor_v2()[:43]),
    telemetry_case("v3_len64_rt_flag_2", sensor_v3()),
    telemetry_case("v3_len44", sensor_v3()[:44]),
    telemetry_case("v3_len43", sensor_v3()[:43]),
    telemetry_case("v3_len36", sensor_v3()[:36]),
    telemetry_case("v4_len64", sensor_v4()),
    telemetry_case("v4_len63", sensor_v4()[:63]),
    telemetry_case("v4_len36", sensor_v4()[:36]),
    telemetry_case("v5_len64", sensor_v5()),
    telemetry_case("v5_len63", sensor_v5()[:63]),
    telemetry_case("v5_len36", sensor_v5()[:36]),
    telemetry_case("v5_rt_off_cal", v5_rt_off),
    telemetry_case("v6_len64", sensor_v6()),
    telemetry_case("v6_len63", sensor_v6()[:63]),
    telemetry_case("v6_len36", sensor_v6()[:36]),
    telemetry_case("v6_with_report_id", b"\x00" + sensor_v6()),
    telemetry_case("v5_with_report_id", b"\x00" + sensor_v5()),
    telemetry_case("v6_report_id_trailing_byte", b"\x00" + sensor_v6() + b"\x00"),
    telemetry_case("v6_len35_invalid", sensor_v6()[:35]),
    telemetry_case("v6_bad_magic", v6_bad_magic),
    telemetry_case("v6_bad_version_0", v6_bad_ver0),
    telemetry_case("v6_bad_version_7", v6_bad_ver7),
    telemetry_case("v6_bad_version_255", v6_bad_ver_high),
    telemetry_case("all_zero_64", bytes(64)),
    telemetry_case("empty", b""),
    telemetry_case("v6_nonzero_65_prefix", b"\x01" + sensor_v6()),
    telemetry_case("v6_zero_prefix_garbage", b"\x00" + bytes(64)),
    telemetry_case("v6_seed1", sensor_v6(1)),
    telemetry_case("v1_seed1", sensor_v1(1)),
]

# ---------------------------------------------------------------------------
# MD frames: builders, errors, parser
# ---------------------------------------------------------------------------


def md_build(name: str, **args) -> dict:
    return {"name": name, "hex": None, **args}


md_builds = []


def add_build(result, **args) -> None:
    assert isinstance(result, (bytes, bytearray)) and len(result) == 64, len(result)
    md_builds.append({**args, "hex": hx(result)})


add_build(v.build_md_ping(session=0x12, seq=0x3456), builder="ping", session=0x12, seq=0x3456)
add_build(v.build_md_ping(session=0, seq=0), builder="ping", session=0, seq=0)
add_build(v.build_md_ping(255, 65535), builder="ping", session=255, seq=65535)
add_build(v.build_md_stream_ctrl(True, session=7, seq=99), builder="stream_ctrl", enable=True, session=7, seq=99)
add_build(v.build_md_stream_ctrl(False, session=7, seq=100), builder="stream_ctrl", enable=False, session=7, seq=100)
add_build(v.build_md_stream_ctrl(True, session=0, seq=0), builder="stream_ctrl", enable=True, session=0, seq=0)
add_build(v.build_md_echo(b"", session=0, seq=0, offset=0), builder="echo", payload="", session=0, seq=0, offset=0)
add_build(
    v.build_md_echo(b"abc", session=7, seq=99, offset=0xCAFEBABE),
    builder="echo",
    payload=hx(b"abc"),
    session=7,
    seq=99,
    offset=0xCAFEBABE,
)
add_build(
    v.build_md_echo(bytes(range(48)), session=0xFF, seq=0xFFFF, offset=0xFFFFFFFF),
    builder="echo",
    payload=hx(bytes(range(48))),
    session=0xFF,
    seq=0xFFFF,
    offset=0xFFFFFFFF,
)
add_build(
    v.build_md_start_store(5, 2, 0x12345678, 0xDEADBEEF, session=7, seq=9),
    builder="start_store",
    asset_id=5,
    asset_type=2,
    asset_bytes=0x12345678,
    crc32=0xDEADBEEF,
    session=7,
    seq=9,
)
add_build(
    v.build_md_start_store(255, 1, 0xFFFFFFFF, 0xFFFFFFFF, session=0, seq=0),
    builder="start_store",
    asset_id=255,
    asset_type=1,
    asset_bytes=0xFFFFFFFF,
    crc32=0xFFFFFFFF,
    session=0,
    seq=0,
)
add_build(
    v.build_md_data(b"hello", 0x12345678, session=1, seq=2),
    builder="data",
    chunk=hx(b"hello"),
    offset=0x12345678,
    session=1,
    seq=2,
)
add_build(v.build_md_data(b"", 0, session=1, seq=3), builder="data", chunk="", offset=0, session=1, seq=3)
add_build(
    v.build_md_data(bytes(range(48)), 0xFFFFFFFF, session=255, seq=65535),
    builder="data",
    chunk=hx(bytes(range(48))),
    offset=0xFFFFFFFF,
    session=255,
    seq=65535,
)
add_build(v.build_md_commit(123456, session=1, seq=3), builder="commit", asset_bytes=123456, session=1, seq=3)
add_build(
    v.build_md_commit(0xFFFFFFFF, session=255, seq=65535),
    builder="commit",
    asset_bytes=0xFFFFFFFF,
    session=255,
    seq=65535,
)
add_build(v.build_md_delete(42, session=1, seq=4), builder="delete", asset_id=42, session=1, seq=4)
add_build(v.build_md_delete(255, session=2, seq=5), builder="delete", asset_id=255, session=2, seq=5)
add_build(v.build_md_query(0xFF, session=1, seq=6), builder="query", index=255, session=1, seq=6)
add_build(v.build_md_query(0, session=2, seq=7), builder="query", index=0, session=2, seq=7)
add_build(v.build_md_query(3, session=1, seq=8), builder="query", index=3, session=1, seq=8)
add_build(v.build_md_play(0, session=1, seq=9), builder="play", asset_id=0, session=1, seq=9)
add_build(v.build_md_play(7, session=3, seq=10), builder="play", asset_id=7, session=3, seq=10)
add_build(v.build_md_play(255, session=1, seq=11), builder="play", asset_id=255, session=1, seq=11)
add_build(v.build_md_stop(session=1, seq=12), builder="stop", session=1, seq=12)
add_build(v.build_md_stop(session=2, seq=13), builder="stop", session=2, seq=13)
add_build(v.build_md_abort(session=1, seq=14), builder="abort", session=1, seq=14)
add_build(v.build_md_abort(session=2, seq=15), builder="abort", session=2, seq=15)
add_build(
    v.build_md_fw_begin(0x10000, 0x12345678, 0x08000000, session=2, seq=16),
    builder="fw_begin",
    fw_size=0x10000,
    fw_crc32=0x12345678,
    target_base=0x08000000,
    session=2,
    seq=16,
)
add_build(
    v.build_md_fw_begin(0xFFFFFFFF, 0xFFFFFFFF, 0xFFFFFFFF, session=255, seq=65535),
    builder="fw_begin",
    fw_size=0xFFFFFFFF,
    fw_crc32=0xFFFFFFFF,
    target_base=0xFFFFFFFF,
    session=255,
    seq=65535,
)
add_build(
    v.build_md_fw_data(b"\x00", 0, session=2, seq=18),
    builder="fw_data",
    chunk="00",
    offset=0,
    session=2,
    seq=18,
)
add_build(
    v.build_md_fw_data(bytes(range(48)), 0xFFFFFFF0, session=2, seq=19),
    builder="fw_data",
    chunk=hx(bytes(range(48))),
    offset=0xFFFFFFF0,
    session=2,
    seq=19,
)
add_build(
    v.build_md_fw_data(b"OTA", 1234, session=2, seq=20),
    builder="fw_data",
    chunk=hx(b"OTA"),
    offset=1234,
    session=2,
    seq=20,
)
add_build(
    v.build_md_fw_commit(0x10000, 0x12345678, session=2, seq=21),
    builder="fw_commit",
    fw_size=0x10000,
    fw_crc32=0x12345678,
    session=2,
    seq=21,
)
add_build(
    v.build_md_fw_commit(0xFFFFFFFF, 0xFFFFFFFF, session=255, seq=65535),
    builder="fw_commit",
    fw_size=0xFFFFFFFF,
    fw_crc32=0xFFFFFFFF,
    session=255,
    seq=65535,
)
add_build(v.build_md_fw_abort(session=2, seq=22), builder="fw_abort", session=2, seq=22)
add_build(v.build_md_fw_abort(session=2, seq=23), builder="fw_abort", session=2, seq=23)
add_build(
    v.build_md_frame(0x99, b"\x01\x02\x03", session=0x12, flags=0x05, seq=0x1234, offset=0x89ABCDEF, version=1),
    builder="frame",
    msg_type=0x99,
    payload="010203",
    session=0x12,
    flags=0x05,
    seq=0x1234,
    offset=0x89ABCDEF,
    version=1,
)
add_build(
    v.build_md_frame(0x00, b"", session=0, flags=0xF0, seq=0, offset=0, version=0x7F),
    builder="frame",
    msg_type=0x00,
    payload="",
    session=0,
    flags=0xF0,
    seq=0,
    offset=0,
    version=0x7F,
)
add_build(
    v.build_md_frame(
        0x7E,
        bytes(range(48)),
        session=255,
        flags=255,
        seq=65535,
        offset=0xFFFFFFFF,
        version=255,
    ),
    builder="frame",
    msg_type=0x7E,
    payload=hx(bytes(range(48))),
    session=255,
    flags=255,
    seq=65535,
    offset=0xFFFFFFFF,
    version=255,
)

md_build_errors = []


def add_build_error(builder: str, error: str, **args) -> None:
    md_build_errors.append({"builder": builder, "error": error, **args})


try:
    v.build_md_echo(bytes(49), session=1, seq=1, offset=0)
except Exception as exc:  # noqa: BLE001
    add_build_error("echo", str(exc), payload=hx(bytes(49)), session=1, seq=1, offset=0)
try:
    v.build_md_data(bytes(49), 0, session=1, seq=1)
except Exception as exc:  # noqa: BLE001
    add_build_error("data", str(exc), chunk=hx(bytes(49)), offset=0, session=1, seq=1)
try:
    v.build_md_fw_data(b"", 0, session=2, seq=1)
except Exception as exc:  # noqa: BLE001
    add_build_error("fw_data", str(exc), chunk="", offset=0, session=2, seq=1)
try:
    v.build_md_fw_data(bytes(49), 0, session=2, seq=1)
except Exception as exc:  # noqa: BLE001
    add_build_error("fw_data", str(exc), chunk=hx(bytes(49)), offset=0, session=2, seq=1)
try:
    v.build_md_frame(1, bytes(49), session=0, flags=0, seq=0, offset=0, version=1)
except Exception as exc:  # noqa: BLE001
    add_build_error(
        "frame",
        str(exc),
        msg_type=1,
        payload=hx(bytes(49)),
        session=0,
        flags=0,
        seq=0,
        offset=0,
        version=1,
    )


def md_parse_case(name: str, frame) -> dict:
    parsed = v.parse_md_frame(bytes(frame))
    if parsed is not None:
        parsed = dict(parsed)
        parsed["payload"] = list(parsed["payload"])
    return {"name": name, "hex": hx(frame), "expected": parsed}


ping_full = v.build_md_ping(session=0x12, seq=0x3456)
echo_full = v.build_md_echo(bytes(range(48)), session=7, seq=99, offset=0x12345678)
stream_pause = v.build_md_stream_ctrl(False, session=7, seq=100)

bad_crc_payload = bytearray(echo_full)
bad_crc_payload[20] ^= 0xFF
bad_crc_flags = bytearray(echo_full)
bad_crc_flags[5] ^= 0x01
bad_crc_rx = bytearray(ping_full)
bad_crc_rx[14] ^= 0x80
bad_payload_len_49 = bytearray(echo_full)
bad_payload_len_49[12] = 49
bad_payload_len_49[13] = 0
bad_magic = bytearray(ping_full)
bad_magic[0] = 0x00
bad_magic[1] = 0x00

ping_payload = bytes([1, 64, 64, 48, 1, 7]) + struct.pack("<H", 1000)
ping_with_payload = v.build_md_frame(v.MD_TYPE_PING, ping_payload, session=0x22, seq=0x1234, offset=0)
ping_payload_off = bytes([1, 64, 64, 48, 0, 7]) + struct.pack("<H", 8000)
ping_stream_off = v.build_md_frame(v.MD_TYPE_PING, ping_payload_off, session=0x22, seq=0x1235, offset=0)
ping_payload_short = v.build_md_frame(v.MD_TYPE_PING, ping_payload[:7], session=0x22, seq=0x1236, offset=0)
ping_error = v.build_md_frame(v.MD_TYPE_PING, ping_payload, session=0x22, seq=0x1237, offset=0, flags=v.MD_FLAG_ERR)
error_resp = v.build_md_frame(
    v.MD_TYPE_DATA, b"\x03", session=3, flags=v.MD_FLAG_ERR, seq=0x1111, offset=0x77
)
ack_error_resp = v.build_md_frame(
    v.MD_TYPE_ECHO, b"\x05", session=3, flags=v.MD_FLAG_ACK | v.MD_FLAG_ERR, seq=0x1112, offset=0x78
)
error_empty_payload = v.build_md_frame(v.MD_TYPE_DATA, b"", session=1, flags=v.MD_FLAG_ERR, seq=2, offset=0)
all_flags_resp = v.build_md_frame(0x02, b"\x09", session=4, flags=0x07, seq=0x2222, offset=0x33)
ack_data = v.build_md_frame(v.MD_TYPE_DATA, bytes(range(8)), session=1, flags=v.MD_FLAG_ACK, seq=0x44, offset=0x55)
version_255 = v.build_md_frame(0x7E, b"xyz", session=1, flags=0, seq=1, offset=2, version=255)

md_parse_cases = [
    md_parse_case("ping", ping_full),
    md_parse_case("echo_full_48", echo_full),
    md_parse_case("echo_zero_prefixed_65", b"\x00" + echo_full),
    md_parse_case("echo_zero_prefixed_trailing_66", b"\x00" + echo_full + b"\x00"),
    md_parse_case("stream_pause", stream_pause),
    md_parse_case("bad_crc_payload", bad_crc_payload),
    md_parse_case("bad_crc_flags", bad_crc_flags),
    md_parse_case("bad_rx_crc", bad_crc_rx),
    md_parse_case("payload_len_49_invalid", bad_payload_len_49),
    md_parse_case("truncated_payload_20", echo_full[:20]),
    md_parse_case("truncated_header_15", echo_full[:15]),
    md_parse_case("ping_header_only_16", ping_full[:16]),
    md_parse_case("bad_magic", bad_magic),
    md_parse_case("bare_MD", b"MD"),
    md_parse_case("empty", b""),
    md_parse_case("ping_with_payload", ping_with_payload),
    md_parse_case("ping_stream_off", ping_stream_off),
    md_parse_case("ping_payload_short_7", ping_payload_short),
    md_parse_case("ping_with_error_flag", ping_error),
    md_parse_case("error_response", error_resp),
    md_parse_case("ack_error_response", ack_error_resp),
    md_parse_case("error_empty_payload", error_empty_payload),
    md_parse_case("all_flags", all_flags_resp),
    md_parse_case("ack_data_payload", ack_data),
    md_parse_case("version_255", version_255),
    md_parse_case("echo_with_trailing_junk", echo_full + b"junk"),
]

is_md_cases = []
for frame in [
    ping_full,
    b"\x00" + ping_full,
    b"MD",
    b"\x00MD",
    b"MDX",
    b"MD\x00",
    b"MDMD",
    b"",
    b"M",
    b"\x00M",
    b"\x00\x00MD",
    b"mD",
    bytes(v.VND_IN_MAGIC) + bytes(62),
    b"\x00" + bytes(v.VND_IN_MAGIC) + bytes(62),
    b"X",
    b"\x00\x00\x00",
]:
    is_md_cases.append({"hex": hx(frame), "value": bool(v.is_md_frame(frame))})

# ---------------------------------------------------------------------------
# Calibration text, travel conversion, optional mm helpers
# ---------------------------------------------------------------------------
cal_text = [{"status": i, "text": v.cal_status_text(i)} for i in range(256)]

travel_to_mm = [
    {"pos": p, "bits": f64_bits(v.travel_pos_to_mm(p))}
    for p in [-100, -1, 0, 1, 683, 1024, 2048, 2340, 4094, 4095, 4096, 100000]
]
mm_values = [
    0.0,
    -0.0,
    0.001,
    0.01,
    0.05,
    0.1,
    0.15,
    0.25,
    0.5,
    0.75,
    1.0,
    1.25,
    1.5,
    1.75,
    2.0,
    2.25,
    2.34,
    2.5,
    2.75,
    3.0,
    3.25,
    3.4,
    3.49,
    3.499,
    3.5,
    3.5000001,
    4.0,
    -0.0001,
    -1.0,
    1170.0,
    float("inf"),
    float("-inf"),
    float("nan"),
]
mm_to_pos = [
    {"bits": f64_bits(x), "pos": int(v.mm_to_travel_pos(x))} for x in mm_values
]
format_mm_cases = [
    {
        "bits": f64_bits(x),
        "text": v.format_mm(x),
    }
    for x in [
        0.0,
        -0.0,
        0.125,
        0.375,
        0.005,
        1.005,
        2.125,
        2.345,
        2.625,
        2.675,
        3.495,
        3.5,
        4.0,
        -1.0,
        0.15,
        2.0,
        1.5,
        float("nan"),
        float("inf"),
        float("-inf"),
    ]
]
parse_mm_cases = []
for text in [
    "",
    "  ",
    "0",
    "2.0",
    "3.5",
    "-0.1",
    "3.51",
    "abc",
    "+1.5",
    "1e0",
    "1_0",
    "nan",
    "INF",
    "inf",
    "Infinity",
    ".5",
    "1.",
    " 1.25 ",
    "0.0001",
    "3.5000001",
]:
    try:
        value = v.parse_mm_threshold(text)
        parse_mm_cases.append(
            {"input": text, "ok": True, "bits": f64_bits(value), "error": None}
        )
    except Exception as exc:  # noqa: BLE001
        parse_mm_cases.append(
            {"input": text, "ok": False, "bits": None, "error": str(exc)}
        )

# ---------------------------------------------------------------------------
# Keycode helpers
# ---------------------------------------------------------------------------
parse_usage_inputs = []
for k in v._USAGE_CHAR_TO_CODE.keys():  # noqa: SLF001 - golden source is the table
    parse_usage_inputs.append(k)
parse_usage_inputs += [
    "",
    " ",
    "  ",
    "\t",
    "-",
    "—",
    "0x00",
    "0x01",
    "0x04",
    "0x1A",
    "0x1a",
    "0XFF",
    "0xff",
    "0x100",
    "0x1FF",
    "0x1_A",
    "0x_1A",
    "0x",
    "0xGG",
    "0X",
    "00",
    "01",
    "09",
    "10",
    "25",
    "26",
    "30",
    "99",
    "255",
    "256",
    "999",
    "000",
    "001",
    "-1",
    "+1",
    "1.0",
    "1_0",
    "f1",
    "F12",
    "F13",
    "F24",
    "F25",
    "Esc",
    "Escape",
    "esc",
    "LEFT",
    "RIGHT",
    "Space",
    "SPACE",
    "Enter",
    "TAB",
    "Tab",
    "Backspace",
    "BS",
    "INS",
    "HOME",
    "PAGEUP",
    "MINUS",
    "PLUS",
    "DELETE",
    "DEL",
    "CAPS",
    "  F5  ",
    "\tA\n",
    "Ab",
    "ß",
]
seen = set()
ordered_usage_inputs = []
for t in parse_usage_inputs:
    if t not in seen:
        seen.add(t)
        ordered_usage_inputs.append(t)

parse_usage_cases = [
    {"input": t, "value": int(v.parse_usage_keycode(t))} for t in ordered_usage_inputs
]
usage_to_text_cases = [{"usage": i, "text": usage_to_text(i)} for i in range(256)]


def py_result(fn, t):
    try:
        usage, text = fn(t)
        return {"ok": True, "usage": int(usage), "text": text, "error": None}
    except Exception as exc:  # noqa: BLE001
        return {"ok": False, "usage": None, "text": None, "error": str(exc)}


lookup_inputs = list(ordered_usage_inputs) + [
    " F1 ",
    "f1",
    "f24",
    "Ins",
    "PgUp",
    "PgDn",
    "Dash",
    "dash",
    "0xFFF",
    "0x0",
    "0x0000001A",
]
seen = set()
lookup_cases = []
for t in lookup_inputs:
    if t in seen:
        continue
    seen.add(t)
    py = py_result(lookup_key_bind, t)
    if py["ok"]:
        rust = dict(py)
        rust["extension"] = False
    else:
        stripped = t.strip()
        upper = stripped.upper()
        allowed_extension = (
            stripped != ""
            and not stripped.startswith(("0x", "0X"))
            and len(upper) > 1
            and upper in v._USAGE_CHAR_TO_CODE
            and v._USAGE_CHAR_TO_CODE[upper] > 0
        )
        if allowed_extension:
            usage = v._USAGE_CHAR_TO_CODE[upper]
            rust = {
                "ok": True,
                "usage": int(usage),
                "text": usage_to_text(int(usage)),
                "error": None,
                "extension": True,
            }
        else:
            rust = dict(py)
            rust["extension"] = False
    lookup_cases.append({"input": t, "python": py, "rust": rust})

# The capture helper is a Rust-only convenience; expected usages match the
# Python Qt mapping in ui_widgets.py (with egui::Key Debug token names).
CAPTURED = [
    ("ArrowUp", 0x52),
    ("ArrowDown", 0x51),
    ("ArrowLeft", 0x50),
    ("ArrowRight", 0x4F),
    ("Escape", 0x29),
    ("Enter", 0x28),
    ("Backspace", 0x2A),
    ("Tab", 0x2B),
    ("Space", 0x2C),
    ("Minus", 0x2D),
    ("Plus", 0x2E),
    ("Equals", 0x2E),
    ("OpenBracket", 0x2F),
    ("CloseBracket", 0x30),
    ("Backslash", 0x31),
    ("Semicolon", 0x33),
    ("Quote", 0x34),
    ("Backtick", 0x35),
    ("Comma", 0x36),
    ("Period", 0x37),
    ("Slash", 0x38),
    ("CapsLock", 0x39),
    ("Insert", 0x49),
    ("Home", 0x4A),
    ("PageUp", 0x4B),
    ("Delete", 0x4C),
    ("End", 0x4D),
    ("PageDown", 0x4E),
    ("Num0", 0x27),
    ("Num1", 0x1E),
    ("Num2", 0x1F),
    ("Num3", 0x20),
    ("Num4", 0x21),
    ("Num5", 0x22),
    ("Num6", 0x23),
    ("Num7", 0x24),
    ("Num8", 0x25),
    ("Num9", 0x26),
    ("A", 0x04),
    ("z", 0x1D),
    ("F1", 0x3A),
    ("F12", 0x45),
    ("F13", 0x68),
    ("F24", 0x73),
    ("0", 0x27),
    ("9", 0x26),
]
captured_cases = [
    {"token": t, "usage": u, "text": usage_to_text(u)} for t, u in CAPTURED
]

# ---------------------------------------------------------------------------
# Selected constants (sanity anchors, compared by the Rust test)
# ---------------------------------------------------------------------------
CONST_NAMES = [
    "DEFAULT_VID",
    "DEFAULT_PID",
    "DEFAULT_USAGE_PAGE",
    "DEFAULT_USAGE",
    "VND_IN_FMT_VER_MIN",
    "VND_IN_FMT_VER_MAX",
    "VND_IN_REPORT_LEN",
    "VND_OUT_REPORT_LEN",
    "MD_PROTO_VERSION",
    "MD_HDR_LEN",
    "MD_MAX_PAYLOAD_LEN",
    "MD_TYPE_PING",
    "MD_TYPE_STREAM_CTRL",
    "MD_TYPE_ECHO",
    "MD_TYPE_START_STORE",
    "MD_TYPE_DATA",
    "MD_TYPE_COMMIT",
    "MD_TYPE_DELETE",
    "MD_TYPE_QUERY",
    "MD_TYPE_PLAY",
    "MD_TYPE_STOP",
    "MD_TYPE_ABORT",
    "MD_TYPE_FW_BEGIN",
    "MD_TYPE_FW_DATA",
    "MD_TYPE_FW_COMMIT",
    "MD_TYPE_FW_ABORT",
    "MD_FLAG_ACK",
    "MD_FLAG_ERR",
    "MD_FLAG_STREAM_PAUSED",
    "MD_ERR_BAD_VERSION",
    "MD_ERR_BAD_LEN",
    "MD_ERR_BAD_CRC",
    "MD_ERR_UNSUPPORTED",
    "MD_ERR_NO_SPACE",
    "MD_ERR_BAD_STATE",
    "MD_ERR_BAD_OFFSET",
    "MD_ERR_BAD_ASSET",
    "MD_ERR_FLASH_ERR",
    "MD_ERR_NOT_FOUND",
    "MD_ERR_DIR_FULL",
    "MEDIA_ASSET_VERSION",
    "MEDIA_ASSET_TYPE_IMAGE",
    "MEDIA_ASSET_TYPE_GIF",
    "MEDIA_FRAME_WIDTH",
    "MEDIA_FRAME_HEIGHT",
    "MEDIA_FRAME_BYTES",
    "MEDIA_FRAME_FLAG_DELTA",
    "MEDIA_FRAME_FLAG_RAW",
    "MAG_CALIB_DEFAULT_PRESS",
    "MAG_CALIB_DEFAULT_RELEASE",
    "MAG_CALIB_TRAVEL_MAX",
    "CMD_ADC4_PRESS",
    "CMD_ADC4_RELEASE",
    "CMD_ADC1_PRESS",
    "CMD_ADC1_RELEASE",
    "CMD_ADC2_PRESS",
    "CMD_ADC2_RELEASE",
    "CMD_ADC3_PRESS",
    "CMD_ADC3_RELEASE",
    "CMD_RT_SWITCH",
    "CMD_COMMIT_FLASH",
    "CMD_REQUEST_PARAMS",
    "CMD_CALIB",
    "CAL_PHASE_START",
    "CAL_PHASE_REST",
    "CAL_PHASE_BOTTOM",
    "CAL_PHASE_CLEAR",
    "CAL_PHASE_AUTO_START",
    "CAL_PHASE_AUTO_ABORT",
    "CMD_CALIB_CLEAR_ALL",
    "CMD_SET_REPORT_RATE",
    "REPORT_RATE_1K_HZ",
    "REPORT_RATE_8K_HZ",
    "REPORT_RATE_CODE_1K",
    "REPORT_RATE_CODE_8K",
    "CAL_REPORT_UI_IDLE",
    "CAL_REPORT_UI_WAIT_REST",
    "CAL_REPORT_UI_PRESS_BOTTOM",
    "CAL_REPORT_UI_RELEASE",
    "CAL_REPORT_UI_SUCCESS",
    "CAL_REPORT_ERR_FLAG",
]
scalar_constants = {name: int(getattr(v, name)) for name in CONST_NAMES}
float_constants = {
    name: f64_bits(getattr(v, name))
    for name in [
        "MAG_CALIB_DEFAULT_PRESS_MM",
        "MAG_CALIB_DEFAULT_RELEASE_MM",
        "MAG_CALIB_DEFAULT_RT_SENSITIVITY_MM",
        "MAG_CALIB_DEFAULT_RT_DELTA_MM",
        "MAG_CALIB_TRAVEL_MM",
    ]
}
array_constants = {
    "VND_IN_MAGIC": list(v.VND_IN_MAGIC),
    "MD_MAGIC": list(v.MD_MAGIC),
    "MD_TYPE_FW_BEGIN": [v.MD_TYPE_FW_BEGIN],
    "CMD_RT_SENSITIVITY_BY_SLOT": list(v.CMD_RT_SENSITIVITY_BY_SLOT),
    "CMD_RT_RELEASE_BY_SLOT": list(v.CMD_RT_RELEASE_BY_SLOT),
    "CMD_RT_PRESS_BY_SLOT": list(v.CMD_RT_PRESS_BY_SLOT),
    "CMD_PRESS_BY_SLOT": list(v.CMD_PRESS_BY_SLOT),
    "CMD_RELEASE_BY_SLOT": list(v.CMD_RELEASE_BY_SLOT),
    "CMD_SET_USAGE_BY_SLOT": list(v.CMD_SET_USAGE_BY_SLOT),
    "MEDIA_ASSET_MAGIC": list(v.MEDIA_ASSET_MAGIC),
}
# device_service.UI_TO_FW_SLOT; avoid importing device_service (it imports media_codec).
ui_to_fw_slot = [3, 0, 1, 2]

doc = {
    "source": {
        "python": "vendor_hid_protocol.py",
        "sha256": hashlib.sha256(SOURCE.read_bytes()).hexdigest(),
        "o1c_studio_sha256": hashlib.sha256(STUDIO_SOURCE.read_bytes()).hexdigest(),
        "generator": "protocol_golden_generate.py",
        "note": "Generated by executing vendor_hid_protocol.py; Rust tests never invoke Python.",
    },
    "crc16": crc_cases,
    "vendor_out": vendor_out,
    "all_params": all_params,
    "pad_vendor_out": pad_cases,
    "telemetry": telemetry_cases,
    "md_builds": md_builds,
    "md_build_errors": md_build_errors,
    "md_parse": md_parse_cases,
    "is_md_frame": is_md_cases,
    "cal_text": cal_text,
    "travel_pos_to_mm": travel_to_mm,
    "mm_to_travel_pos": mm_to_pos,
    "format_mm": format_mm_cases,
    "parse_mm_threshold": parse_mm_cases,
    "keycode": {
        "parse_usage": parse_usage_cases,
        "usage_to_text": usage_to_text_cases,
        "lookup": lookup_cases,
        "captured": captured_cases,
    },
    "scalar_constants": scalar_constants,
    "float_constants": float_constants,
    "array_constants": array_constants,
    "ui_to_fw_slot": ui_to_fw_slot,
}

OUT.write_text(
    json.dumps(doc, ensure_ascii=False, indent=1, sort_keys=True) + "\n", encoding="utf-8"
)
print("wrote", OUT, OUT.stat().st_size, "bytes")