# Media/firmware parity notes (Pillow 12.3.0, Windows)

Golden fixtures in this directory are produced from the existing Python reference
by:

    <bundled python with Pillow> tests/fixtures/media_generate_goldens.py
    python tests/fixtures/firmware_generate_goldens.py

Both generators are deterministic and only write "media_*"/"firmware_*" files.

## Measured Pillow parity

* 25 convert_media_file golden cases (PNG / BMP / lossless WebP / static GIF /
  animated GIF / animated WebP; cover, contain, crop, invert, threshold, dither,
  speed scaling, max_frames, loop_count, label fallback) are **byte-identical**
  to Python: 0 differing bytes in the MED1 output.
* Lanczos: the Pillow 12.3.0 ImagingResample 8bpc fixed-point algorithm is ported
  exactly (22 precision bits, horizontal then vertical pass, clipped bounds,
  normalised weights) - **0 pixel differences** across the golden matrix,
  including up-scaling tiny images and down-scaling noisy photos.
* Floyd-Steinberg: Pillow Convert.c tobilevel integer error diffusion is ported
  exactly - **0 pixel differences** on all dither goldens.
* JPEG: on media_sample_rgb.jpg, image crate (zune-jpeg) and Pillow
  (libjpeg-turbo) produced 0 differing channel samples out of 24576; the
  resulting 512-byte frame and MED1 were identical. JPEG is still decoder
  dependent in general, so only the 0-difference observation is claimed.
* GIF: hand-built GIFs exercise partial frames, transparency, disposal 0/1/2/3
  and sticky disposal_method. Both the remembered first-frame RGBA
  (load_source_image) and the MED1 output match Python exactly.
* Animated WebP: image crate AnimationDecoder gives the same frames/delays as
  Pillow for the golden sample (default + dither match byte-for-byte).

## Known boundaries

* APNG is decoded as its first frame only (Pillow treats it as animated).
* Truncated/malformed GIFs use the gif crate's tolerance instead of Pillow's.
* GIF frame rectangles extending past the logical screen are clipped to the
  screen (Pillow would grow the canvas).

Demo: media_demo.med1 = 1175 bytes, crc32 0x23336f5a, 16 frames, pages 1,
raw_bytes 8192, RLE 15 / DELTA 1 / RAW 0, all delays 60 ms.
Default O1C frame: 512 bytes, crc32 0x753b799f.
