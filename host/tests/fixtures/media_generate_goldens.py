#!/usr/bin/env python3
"""Regenerate the media golden fixtures for the Rust port.

Run with the bundled Python (has Pillow):
  python tests/fixtures/media_generate_goldens.py

The generated files are checked into the tree; tests never run this script.
Goldens come from the *existing Python reference* media_codec.py (Pillow 12.3.0).
"""
from __future__ import annotations

import hashlib
import json
import os
import random
import struct
import sys
import zlib
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
sys.path.insert(0, str(ROOT))

from PIL import Image  # noqa: E402
import PIL  # noqa: E402
import media_codec as mc  # noqa: E402

print("workspace:", ROOT, "Pillow", PIL.__version__)


def sha(b: bytes) -> str:
    return hashlib.sha256(b).hexdigest()


def stats(a) -> dict:
    return {
        "data_len": len(a.data),
        "asset_type": a.asset_type,
        "label": a.label,
        "frame_count": a.frame_count,
        "loop_count": a.loop_count,
        "pages": a.pages,
        "crc32": a.crc32,
        "raw_bytes": a.raw_bytes,
        "rle_frames": a.rle_frames,
        "delta_frames": a.delta_frames,
        "raw_frames": a.raw_frames,
        "frame_delays_ms": list(a.frame_delays_ms),
    }


# --------------------------------------------------------------------------
# deterministic source images
# --------------------------------------------------------------------------
def make_sample_rgba() -> Image.Image:
    w, h = 160, 96
    im = Image.new("RGBA", (w, h))
    px = im.load()
    for y in range(h):
        for x in range(w):
            r = (x * 255) // (w - 1)
            g = (y * 255) // (h - 1)
            b = ((x * 3 + y * 7) ^ (x * y)) & 0xFF
            if (x - 115) ** 2 + (y - 38) ** 2 <= 22 ** 2:
                r, g, b = 250, 250, 250
            a = 255
            if x < 30:
                a = 0 if (x + y) % 2 == 0 else 128
            px[x, y] = (r, g, b, a)
    return im


def make_sample_rgb() -> Image.Image:
    w, h = 96, 64
    im = Image.new("RGB", (w, h))
    px = im.load()
    for y in range(h):
        for x in range(w):
            px[x, y] = ((x * 7) % 256, (y * 11) % 256, ((x + y) * 5) % 256)
    return im


def make_sample_tall() -> Image.Image:
    w, h = 80, 100
    im = Image.new("RGB", (w, h))
    px = im.load()
    for y in range(h):
        for x in range(w):
            v = ((x * 13 + y * 3) % 256, (x * 5) % 256, (255 - y * 2) % 256)
            if abs(x - w // 2) + abs(y - 30) < 16:
                v = (255, 255, 255)
            px[x, y] = v
    return im


def make_tiny() -> Image.Image:
    return Image.new("RGB", (3, 2), (0, 0, 0)) if False else Image.frombytes(
        "RGB", (3, 2), bytes([250, 10, 10, 10, 240, 10, 10, 10, 250,
                              200, 200, 200, 20, 20, 20, 90, 90, 90]))


def make_wide() -> Image.Image:
    w, h = 300, 40
    im = Image.new("RGB", (w, h))
    px = im.load()
    for y in range(h):
        for x in range(w):
            px[x, y] = ((x * 9) % 256, (y * 6) % 256, (x ^ (y * 31)) % 256)
    return im


# --------------------------------------------------------------------------
# hand-made GIF writer (literal-only LZW with frequent CLEAR codes)
# --------------------------------------------------------------------------
def _pack_codes(codes, width):
    out = bytearray()
    acc = 0
    nbits = 0
    for c in codes:
        acc |= c << nbits
        nbits += width
        while nbits >= 8:
            out.append(acc & 0xFF)
            acc >>= 8
            nbits -= 8
    if nbits:
        out.append(acc & 0xFF)
    return bytes(out)


def _lzw_literal(pixels, min_code_size):
    clear = 1 << min_code_size
    eoi = clear + 1
    width = min_code_size + 1
    per = max(1, (1 << (width - 1)) - (eoi + 1))
    codes = [clear]
    for i, p in enumerate(pixels):
        codes.append(p)
        if (i + 1) % per == 0:
            codes.append(clear)
    codes.append(eoi)
    return _pack_codes(codes, width)


def _blocked(data):
    out = bytearray()
    for i in range(0, len(data), 255):
        c = data[i:i + 255]
        out.append(len(c))
        out += c
    out.append(0)
    return bytes(out)


def make_handmade_gif(path, palette, frames, screen=(20, 10), loop=0, bg=0):
    w, h = screen
    n = len(palette)
    bits = max(1, (n - 1).bit_length())
    size = 1 << bits
    pal = bytearray(b for rgb in palette for b in rgb) + bytes(3 * (size - n))
    out = bytearray(b"GIF89a")
    out += struct.pack("<HHBBB", w, h, 0x80 | 0x70 | (bits - 1), bg, 0)
    out += pal
    if loop is not None:
        out += b"\x21\xff\x0bNETSCAPE2.0\x03\x01" + struct.pack("<H", loop) + b"\x00"
    for f in frames:
        transp = f.get("transp")
        packed = (f.get("disposal", 0) << 2) | (1 if transp is not None else 0)
        out += b"\x21\xf9\x04" + bytes([packed]) + struct.pack("<H", f.get("delay", 5))
        out += bytes([transp or 0]) + b"\x00"
        l, t, fw, fh = f["rect"]
        px = f["pixels"]
        out += b"\x2c" + struct.pack("<HHHH", l, t, fw, fh) + b"\x00"
        out += bytes([bits + 1]) + _blocked(_lzw_literal(px, bits + 1))
    out += b"\x3b"
    Path(path).write_bytes(out)


def solid(w, h, idx):
    return [idx] * (w * h)


# --------------------------------------------------------------------------
# Pillow-saved animated GIFs
# --------------------------------------------------------------------------
def build_anim_pillow(path):
    w, h = 48, 32
    base = [(8, 12, 20), (240, 180, 40), (30, 200, 240), (220, 60, 90),
            (80, 220, 90), (245, 245, 245), (100, 60, 200), (60, 60, 60)]
    flat = [c for rgb in base for c in rgb] + [0] * (768 - 3 * len(base))
    frames = []
    for i in range(6):
        im = Image.new("P", (w, h))
        im.putpalette(flat)
        p = im.load()
        for y in range(h):
            for x in range(w):
                if x < 8 + i * 4 and (i % 2 == 0):
                    idx = 1
                elif ((x + 2 * i) // 6 + y // 5) % 3 == 0:
                    idx = 2
                elif (x - 40) ** 2 + (y - 20) ** 2 <= (5 + i) ** 2:
                    idx = 3 + (i % 3)
                else:
                    idx = 0
                p[x, y] = idx
        frames.append(im)
    frames[0].save(path, save_all=True, append_images=frames[1:],
                   duration=[30, 70, 0, 130, 50, 200], loop=0,
                   disposal=[0, 2, 1, 3, 2, 0], optimize=True)


def build_anim_tr(path):
    w, h = 48, 32
    base = [(5, 7, 11), (240, 180, 30), (30, 200, 250), (255, 255, 255),
            (200, 30, 80), (30, 80, 200), (250, 250, 120), (30, 30, 30)]
    flat = [c for rgb in base for c in rgb] + [0] * (768 - 3 * len(base))
    frames = []
    for i in range(5):
        im = Image.new("P", (w, h), 0)
        im.putpalette(flat)
        p = im.load()
        for y in range(h):
            for x in range(w):
                if (x * 3 + y * 5 + i * 17) % 23 < 7:
                    p[x, y] = 1
                if 4 + i * 3 <= x < 16 + i * 3 and 2 + i * 2 <= y < 10 + i * 2:
                    p[x, y] = 2
                if (x - 40) ** 2 + (y - 8 - i * 3) ** 2 <= 16:
                    p[x, y] = 3 + i % 2
        frames.append(im)
    frames[0].save(path, save_all=True, append_images=frames[1:],
                   duration=[20, 50, 110, 240, 10], loop=0,
                   disposal=[1, 2, 3, 1, 2], transparency=0, optimize=False)


def build_anim_webp(path):
    w, h = 32, 24
    frames = []
    for i in range(4):
        im = Image.new("RGBA", (w, h), (0, 0, 0, 0))
        px = im.load()
        for y in range(h):
            for x in range(w):
                if (x - 8 - i * 4) ** 2 + (y - 12) ** 2 <= 36:
                    px[x, y] = (240, 50 + i * 40, 30, 255)
                elif (x + y + i) % 11 < 2:
                    px[x, y] = (20, 200, 250, 128)
        frames.append(im)
    frames[0].save(path, save_all=True, append_images=frames[1:],
                   duration=[50, 80, 120, 200], loop=0, lossless=True)


def build_static_gif(path, src):
    q = src.convert("P", palette=Image.Palette.ADAPTIVE, colors=64)
    q.save(path, optimize=False)


# --------------------------------------------------------------------------
# build fixtures
# --------------------------------------------------------------------------
def main():
    # default O1C frame + demo asset
    (HERE / "media_default_o1c.bin").write_bytes(mc.render_text_frame("O1C"))
    demo = mc.build_demo_asset("DEMO")
    (HERE / "media_demo.med1").write_bytes(demo.data)

    rgba = make_sample_rgba()
    rgb = make_sample_rgb()
    tall = make_sample_tall()
    tiny = make_tiny()
    wide = make_wide()

    rgba.save(HERE / "media_sample_rgba.png")
    rgb.save(HERE / "media_sample_rgb.png")
    rgb.save(HERE / "media_sample_rgb.bmp")
    rgb.save(HERE / "media_sample_rgb.webp", lossless=True, quality=100)
    rgb.save(HERE / "media_sample_rgb.jpg", quality=90, subsampling=0)
    tall.save(HERE / "media_sample_tall.png")
    tiny.save(HERE / "media_tiny.png")
    wide.save(HERE / "media_sample_wide.png")

    build_anim_pillow(HERE / "media_anim_pillow.gif")
    build_anim_tr(HERE / "media_anim_tr.gif")
    build_static_gif(HERE / "media_static.gif", rgb)
    build_anim_webp(HERE / "media_anim_webp.webp")

    pal = [(10, 20, 30), (200, 50, 50), (50, 200, 50), (50, 50, 200)]
    hand_a = [
        dict(rect=(4, 2, 8, 4), pixels=solid(8, 4, 1), delay=5, disposal=1),
        dict(rect=(2, 1, 5, 5), pixels=solid(5, 5, 2), delay=7, disposal=2),
        dict(rect=(10, 0, 6, 6), pixels=solid(6, 6, 3), delay=9, disposal=3),
        dict(rect=(0, 8, 20, 2), pixels=solid(20, 2, 1), delay=11, disposal=0),
    ]
    make_handmade_gif(HERE / "media_anim_hand.gif", pal, hand_a)
    hand_b = [
        dict(rect=(4, 2, 8, 4), pixels=solid(8, 4, 1), delay=5, disposal=2, transp=0),
        dict(rect=(2, 1, 5, 5), pixels=solid(5, 5, 2), delay=7, disposal=3, transp=0),
        dict(rect=(10, 0, 6, 6), pixels=solid(6, 6, 3), delay=9, disposal=1, transp=0),
        dict(rect=(0, 8, 20, 2), pixels=solid(20, 2, 1), delay=11, disposal=0, transp=0),
    ]
    make_handmade_gif(HERE / "media_anim_hand_tr.gif", pal, hand_b)

    # ---------------- conversion golden cases ----------------
    cases = []

    def add_case(name, image, **kw):
        args = dict(label="", loop_count=0, threshold=128, dither=False, invert=False,
                    fit_mode="cover", speed_scale=1.0, max_frames=180, crop_box=None)
        args.update(kw)
        a = mc.convert_media_file(str(HERE / image), **args)
        out = HERE / ("media_case_" + name + ".med1")
        out.write_bytes(a.data)
        opts = dict(args)
        if opts["crop_box"] is not None:
            opts["crop_box"] = list(opts["crop_box"])
        cases.append({"name": name, "image": image, "options": opts,
                      "expected_file": out.name, "stats": stats(a)})
        print("case", name, len(a.data), hex(a.crc32), a.rle_frames, a.delta_frames, a.raw_frames)

    add_case("png_cover_threshold", "media_sample_rgba.png", label="PNGCOVER")
    add_case("png_cover_dither", "media_sample_rgba.png", label="DITHER", dither=True)
    add_case("png_contain_invert", "media_sample_tall.png", label="TALL", fit_mode="contain",
             invert=True, threshold=100)
    add_case("png_cover_dither_crop", "media_sample_rgba.png", label="CROP", dither=True,
             crop_box=(20, 10, 150, 70))
    add_case("png_label_fallback", "media_sample_rgba.png")
    add_case("png_tiny_dither", "media_tiny.png", label="TINY", dither=True)
    add_case("png_wide_contain_dither", "media_sample_wide.png", label="WIDE",
             fit_mode="contain", dither=True)
    add_case("png_rgb_cover_invert_dither", "media_sample_rgb.png", label="RGB",
             invert=True, dither=True, threshold=90)
    add_case("png_upscale_crop", "media_sample_rgb.png", label="UP", dither=False,
             crop_box=(10, 5, 42, 13), threshold=77)
    add_case("bmp_cover_threshold", "media_sample_rgb.bmp", label="BMP", threshold=120)
    add_case("webp_lossless_cover_dither", "media_sample_rgb.webp", label="WEBP", dither=True)
    add_case("gif_static_threshold", "media_static.gif", label="GIFST", threshold=111)
    add_case("gif_anim_default", "media_anim_pillow.gif", label="ANIM1", loop_count=2)
    add_case("gif_anim_dither_speed", "media_anim_pillow.gif", label="ANIM2", dither=True,
             speed_scale=1.5, max_frames=4, invert=True, loop_count=7,
             crop_box=(4, 3, 44, 29))
    add_case("gif_anim_slow", "media_anim_pillow.gif", label="SLOW", speed_scale=0.25)
    add_case("gif_anim_fast", "media_anim_pillow.gif", label="FAST", speed_scale=4.0)
    add_case("gif_anim_max1", "media_anim_pillow.gif", label="ONE", max_frames=1)
    add_case("gif_anim_default_dither", "media_anim_pillow.gif", label="ANIMD", dither=True)
    add_case("gif_anim_tr_default", "media_anim_tr.gif", label="TR1")
    add_case("gif_anim_tr_dither_crop", "media_anim_tr.gif", label="TR2", dither=True,
             crop_box=(6, 2, 42, 30), speed_scale=2.0, max_frames=3)
    add_case("gif_anim_hand", "media_anim_hand.gif", label="HAND")
    add_case("gif_anim_hand_tr", "media_anim_hand_tr.gif", label="HANDTR")
    add_case("gif_anim_hand_tr_dither", "media_anim_hand_tr.gif", label="HANDTD", dither=True)
    add_case("webp_anim_default", "media_anim_webp.webp", label="WEBPA")
    add_case("webp_anim_dither", "media_anim_webp.webp", label="WEBPD", dither=True)

    # ---------------- source image loader checks ----------------
    source_checks = []
    for image in ["media_sample_rgba.png", "media_sample_tall.png", "media_tiny.png",
                  "media_anim_pillow.gif", "media_anim_tr.gif", "media_static.gif",
                  "media_anim_hand.gif", "media_anim_hand_tr.gif", "media_anim_webp.webp"]:
        img_rgba, w, h, is_anim, n_frames = mc.load_source_image(str(HERE / image))
        base = "media_first_" + Path(image).stem.replace("media_", "") + ".rgba"
        (HERE / base).write_bytes(img_rgba.tobytes())
        source_checks.append({"image": image, "width": w, "height": h,
                              "is_animated": bool(is_anim), "frame_count": int(n_frames),
                              "rgba_file": base,
                              "rgba_sha256": sha(img_rgba.tobytes())})
        print("source", image, w, h, is_anim, n_frames)

    # ---------------- RLE vectors ----------------
    rng = random.Random(20261220)
    vecs = []
    seeds = [b"", b"\x00", b"\x00\x00", b"\x00\x00\x00", b"\x00" * 300,
             bytes(range(256)), bytes([255, 0]) * 130, b"abcabcabc" * 17]
    for n in (1, 2, 3, 5, 17, 63, 128, 129, 255, 256, 511, 512, 777):
        seeds.append(bytes(rng.randrange(256) for _ in range(n)))
    seeds.append(bytes(rng.choice([0, 1, 2]) for _ in range(512)))
    seeds.append(bytes(([7] * 3 + [9] * 2) * 100)[:512])
    for data in seeds:
        enc = mc.rle_encode(data)
        dec = mc.rle_decode(enc, len(data))
        assert dec == data
        vecs.append({"data": data.hex(), "encoded": enc.hex()})
    (HERE / "media_rle_vectors.json").write_text(
        json.dumps({"vectors": vecs}, indent=1), encoding="utf-8")

    # ---------------- synthetic build_med1_asset goldens ----------------
    build_cases = []

    def add_build_case(name, frames, asset_type, label, loop_count):
        eb = mc.build_med1_asset([(bytes(f), d) for f, d in frames], asset_type=asset_type,
                                 label=label, loop_count=loop_count)
        out = HERE / ("media_build_" + name + ".med1")
        out.write_bytes(eb.data)
        build_cases.append({
            "name": name,
            "asset_type": asset_type, "label": label, "loop_count": loop_count,
            "frames": [{"hex": bytes(f).hex(), "delay_ms": d} for f, d in frames],
            "expected_file": out.name, "stats": stats(eb)})
        print("build", name, len(eb.data), hex(eb.crc32), eb.rle_frames, eb.delta_frames,
              eb.raw_frames, repr(eb.label))

    rng2 = random.Random(42)
    noise = bytes(rng2.randrange(256) for _ in range(512))
    noise2 = bytes(rng2.randrange(256) for _ in range(512))
    low_arr = bytearray((i // 16) & 1 for i in range(512))
    low_arr[100:120] = b"\xff" * 20
    low = bytes(low_arr)
    delta_src = bytearray(low)
    delta_src[200:203] = bytes([low[200] ^ 0xFF, low[201] ^ 0x0F, low[202] ^ 0x33])
    delta_src = bytes(delta_src)

    add_build_case("mixed", [(noise, 0), (noise, 5), (low, 70000), (bytes(low), 33),
                             (delta_src, 1000), (noise2, 60)],
                   2, "  MiXeD label!!  ", 3)
    add_build_case("all_raw", [(noise, 100), (noise2, 250), (bytes(reversed(noise)), 100)],
                   1, "RAWONLY", 65535)
    add_build_case("label_empty", [(low, 100)], 1, "中文标签", 0)
    add_build_case("single_demo_frame", [(demo.preview_frames[0], 60)], 1, "one", 1)

    # ---------------- manifest ----------------
    manifest = {
        "pillow_version": PIL.__version__,
        "demo": {"expected_file": "media_demo.med1", "stats": stats(demo),
                 "label": "DEMO", "sha256": sha(demo.data)},
        "default_o1c": {"file": "media_default_o1c.bin", "crc32": zlib.crc32(mc.render_text_frame("O1C")) & 0xFFFFFFFF,
                        "sha256": sha(mc.render_text_frame("O1C"))},
        "cases": cases,
        "source_checks": source_checks,
        "build_cases": build_cases,
    }
    (HERE / "media_goldens.json").write_text(
        json.dumps(manifest, indent=1, ensure_ascii=False), encoding="utf-8")
    print("wrote", len(cases), "cases,", len(build_cases), "build cases,", len(vecs), "rle vectors")


if __name__ == "__main__":
    main()