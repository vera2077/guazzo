# Codec parity: Rust `image` vs WebView2 canvas

Porting Guazzo's import/export off `createImageBitmap` / `canvas.toBlob` onto Rust. Guazzo is 8-bit sRGB, no
ICC, 16384 px/side and 64 MP caps (`app/src/engine/docmeta.ts:14,43`), exports PNG/JPEG/WebP/PSD
(`app/src/ui/exportdlg.ts:9`), reads TIFF itself (`app/src/engine/tiff.ts`). Method: published crate sources
(read, never built), Chromium/Skia/libjpeg-turbo source, specs; unverifiable claims marked **unverified**.
Checked 2026-11-23: `image` 0.25.10, `png` 0.18.1, `zune-jpeg` 0.5.15, `image-webp` 0.2.4, `tiff` 0.11.3.

## 1. The `image` stack: versions, features, purity

`image` 0.25.10 ([docs](https://docs.rs/image/0.25.10/image/)) gates codecs behind features; default
`default-formats` enables avif, bmp, dds, exr, ff, gif, hdr, ico, jpeg, png, pnm, qoi, tga, tiff, webp plus
`rayon` ([features](https://docs.rs/crate/image/0.25.10/features)). Backends
([deps](https://docs.rs/crate/image/0.25.10/), [codec table](https://docs.rs/image/0.25.10/image/codecs/index.html)):

| format | backend (required) | pure Rust | scope |
|---|---|---|---|
| PNG | `png` ^0.18 | yes ([crate](https://docs.rs/png/0.18.1/png/)) | 8/16-bit, palette (+tRNS→RGBA), gray, alpha, Adam7 |
| JPEG | `zune-jpeg` ^0.5.5 + `zune-core` | yes | baseline + progressive, CMYK/YCCK, 8-bit only |
| WebP | `image-webp` ^0.2 | yes, "no unsafe code" in crate+deps ([README](https://github.com/image-rs/image-webp)) | lossy + lossless, alpha, animation |
| GIF | `gif` ^0.14 + `color_quant` | yes | animation, transparency, disposal, interlaced |
| BMP | in `image` | yes | CORE/INFO/V2–V5, 1/4/8/16/24/32 bpp, RLE4/RLE8, bitfields, top-down |
| TIFF | `tiff` ^0.11.2 | yes (`weezl`, `flate2`, `zstd`) | baseline + BigTIFF, strips **and** tiles |

The only C in the graph is AVIF (`avif-native` → libdav1d; `ravif` for encode) — off in `default-formats`,
unused by Guazzo ("uses the libdav1d C library", codec table). `tiff`'s optional `webp` feature pulls
`image-webp`, still pure Rust ([features](https://docs.rs/crate/tiff/0.11.3/features)). Security: `image`
carries two long-fixed advisories ([CRITICAL RUSTSEC-2019-0014](https://rustsec.org/advisories/RUSTSEC-2019-0014.html),
[unsoundness RUSTSEC-2020-0073](https://rustsec.org/advisories/RUSTSEC-2020-0073.html)); the
[libwebp-sys one](https://rustsec.org/advisories/RUSTSEC-2023-0061.html) applies only if you bind libwebp;
`rustsec.org` lists nothing for `png`, `tiff`, `gif`, `jpeg-decoder`, `zune-jpeg`, `image-webp` (pages 404).
Fuzzing is real: `fuzz/` targets in [image](https://github.com/image-rs/image/tree/v0.25.10/fuzz),
[image-tiff](https://github.com/image-rs/image-tiff/tree/main/fuzz),
[image-webp](https://github.com/image-rs/image-webp/tree/main/fuzz); the C libraries are under OSS-Fuzz
([libpng](https://github.com/google/oss-fuzz/tree/master/projects/libpng),
[libjpeg-turbo](https://github.com/google/oss-fuzz/tree/master/projects/libjpeg-turbo),
[libwebp](https://github.com/google/oss-fuzz/tree/master/projects/libwebp)).

## 2. Decode parity with Chrome

### 2.1 JPEG — the hard one

Chrome: Blink → Skia `SkJpegCodec` → libjpeg-turbo, 8-bit. Fancy upsampling is on — `SkJpegCodec.cpp` never
sets `do_fancy_upsampling`, so libjpeg's default `TRUE` applies; `h2v2_fancy_upsample` uses 3/4·near +
1/4·far with row sums rounded `+8`/`+7` ([jdsample.c](https://github.com/libjpeg-turbo/libjpeg-turbo/blob/main/src/jdsample.c)).
Rust: `image` → zune-jpeg, which forces RGB/RGBA/Luma output and lets zune convert the rest
([decoder.rs](https://docs.rs/image/0.25.10/src/image/codecs/jpeg/decoder.rs.html)). zune's scalar IDCT is
the same 13-bit islow family — `CONST_BITS=13`, `FIX_0_541196100=4433`
([jidctint.c](https://github.com/libjpeg-turbo/libjpeg-turbo/blob/main/src/jidctint.c)) vs the same
constants/`SCALE_BITS` in
[idct/scalar.rs](https://docs.rs/zune-jpeg/0.5.15/src/zune_jpeg/idct/scalar.rs.html) — but not bit-exact.
Evidence: Chromium's own experiment tracker
([zune-image#503](https://github.com/etemesi254/zune-image/issues/503)) reports "150 failing test variants
across 45 distinct test names", with the open items being exactly the parity surface — J2 IDCT accuracy, J3
YCbCr coefficient precision/rounding, J4 reduced-size IDCT, J5 fancy chroma rounding + edge extension, J6
progressive smoothing, J8 truncated recovery; J1 (YCCK→CMYK) merged.

Read that as: clean 4:2:0 photos mostly agree, diffs concentrate at chroma edges and saturated colours, at
**≤1 LSB from the IDCT and ≤2 LSB at chroma boundaries** — my inference from the algorithms plus the open
rounding items, **not** a measurement; only a fixture diff gives the real histogram.

Upsampling: zune `(3*near + far + 2) >> 2`
([upsampler/scalar.rs](https://docs.rs/zune-jpeg/0.5.15/src/zune_jpeg/upsampler/scalar.rs.html)); libjpeg
rounds the two-row sum `+8`/`+7` before `>>4`. Same filter, different rounding — the off-by-one at every
chroma transition, exactly J5. YCbCr→RGB: libjpeg tables `RIGHT_SHIFT(FIX(1.40200)*x + ONE_HALF, 16)` etc.
([jdcolor.c](https://github.com/libjpeg-turbo/libjpeg-turbo/blob/main/src/jdcolor.c)); zune uses
`CR_FRAC 26345`, `CB_FRAC −14942`, `C_G_CR 18734`, `C_G_CB −22554`, `YUV_RND 1<<15`, `>>16`. Same intent,
J3 open → expect ±1–2 LSB on saturated pixels. CMYK/YCCK: Chrome asks libjpeg for `JCS_CMYK` and swizzles
in Skia with `(c*k+127)/255` on inverted samples, "crude conversion"
([SkSwizzler_opts.inc](https://github.com/google/skia/blob/main/src/opts/SkSwizzler_opts.inc),
[SkSwizzler.cpp](https://github.com/google/skia/blob/main/src/codec/SkSwizzler.cpp)); `image` asks zune for
RGB, so `color_convert_cymk_to_rgb` runs with `blinn_8x8(c,k)`
([worker.rs](https://docs.rs/zune-jpeg/0.5.15/src/zune_jpeg/worker.rs.html)). I enumerated all 65,536
`(c,k)` pairs: `((x*y+128)*257)>>16` equals `(x*y+127)/255` for **every** pair, so the CMYK multiply is
bit-identical to Skia's portable path; remaining CMYK diffs come from IDCT and YCCK tables, not conversion.

`jpeg-decoder` 0.3.2 is the other pure-Rust option and is worse for parity: stb_image's float IDCT
(`stbi_f2f`, constants −1.847759065 / 0.765366865, plus 4×4/2×2/1×1 scaled variants)
([idct.rs](https://docs.rs/jpeg-decoder/0.3.2/src/jpeg_decoder/idct.rs.html)) — a different rounding family.
Don't mix decoders if you want one visual baseline. Unsupported in Rust, supported by Chrome: arithmetic-coded
JPEG (zune's `ExtendedSequentialDctArithmetic`/`ProgressiveDctArithmetic` are errors,
[errors.rs](https://docs.rs/zune-jpeg/0.5.15/src/zune_jpeg/errors.rs.html)) and 12-bit samples — those
files import today and fail after the port.

### 2.2 WebP

Chrome decodes with libwebp's default **fancy** YUV→RGB. `image-webp` originally matched `dwebp -nofancy`,
diverging so much it was "big enough to be seen with the naked eye"
([#142](https://github.com/image-rs/image-webp/issues/142)); it now exposes
`UpsamplingMethod::{Bilinear, Nearest}`, Bilinear the default and `Nearest` documented as `-nofancy`
([decoder.rs](https://docs.rs/image-webp/0.2.4/src/image_webp/decoder.rs.html)). Even so its reference tests
only require "90+% of pixels bit-exact with the reference" on lossy
([#146](https://github.com/image-rs/image-webp/issues/146)) — *close*, **not** exact, no LSB bound published;
lossless must be exact (spec); speed "generally 70–100% of libwebp".

### 2.3 PNG — exact, with two colour traps

Lossless: identical samples in ⇒ identical pixels out; palette expansion, tRNS→alpha and Adam7 are defined
by [PNG 3rd ed.](https://www.w3.org/TR/png-3/). Not codec issues but still divergences: 16-bit inputs
(Chrome's canvas is 8-bit and Skia downconverts; `image` hands you `Rgb16`), and `gAMA`/`cHRM`/`iCCP`
(Chrome colour-manages to sRGB, `image` does not — §5). For 8-bit sRGB PNGs both are byte-exact.

### 2.4 GIF

`image` composites: keeps a `non_disposed_frame`, blends on `alpha==0`, applies `Any|Keep → keep`,
`Background → clear`, `Previous → restore`, and "intentionally ignore[s] the background color for web
compatibility" ([gif.rs](https://docs.rs/image/0.25.10/src/image/codecs/gif.rs.html)) — which is what
browsers do for animation. The raw `gif` crate returns per-frame buffers and does **not** composite. Chrome
paints only the current frame into a canvas, so a one-shot import should take frame 0.

### 2.5 BMP

`image` handles `BITMAPCOREHEADER`→`BITMAPV5HEADER`, 1/4/8/16/24/32 bpp, RLE4/RLE8, `BI_BITFIELDS` and
negative height (top-down, refused with RLE)
([decoder.rs](https://docs.rs/image/0.25.10/src/image/codecs/bmp/decoder.rs.html)); Skia has its own RLE codec
([SkBmpRLECodec.cpp](https://github.com/google/skia/blob/main/src/codec/SkBmpRLECodec.cpp)). 16-bit expansion
uses 5→8/6→8 lookup tables in `image`, bit replication in Skia — ≤2 LSB, Skia side **unverified**.

## 3. Encoding

### 3.1 PNG can be byte-identical

Chrome's `toBlob("image/png")` sets `options.fCompressionLevel = SkPngRustEncoder::CompressionLevel::kLow`
([image_encoder.cc](https://chromium.googlesource.com/chromium/src/+/main/third_party/blink/renderer/platform/image-encoders/image_encoder.cc));
Skia maps `kLow` to `Level1WithUpFilter` = `set_deflate_compression(png::DeflateCompression::Level(1))` +
`set_filter(png::Filter::Up)` ([FFI.rs](https://skia.googlesource.com/skia/+/main/rust/png/FFI.rs),
[SkPngRustEncoderImpl.cpp](https://skia.googlesource.com/skia/+/main/src/encode/SkPngRustEncoderImpl.cpp)),
and Chromium vendors **png 0.18.1**, the crates.io version
([Cargo.lock](https://chromium.googlesource.com/chromium/src/+/main/third_party/rust/chromium_crates_io/Cargo.lock)).
Recipe: `png` 0.18.1, `Encoder::new`, `Rgba` (Chrome drops to `Rgb` when the pixmap is opaque — match that),
`set_depth(Eight)`, `DeflateCompression::Level(1)`, `Filter::Up`, no other chunks. The two settings are
independent and the default filter is `Filter::Adaptive`
([encoder.rs](https://docs.rs/png/0.18.1/src/png/encoder.rs.html)), so omitting the filter changes every byte;
no timestamps are written, so output is deterministic. Byte-identical is **feasible but not guaranteed**:
`Level(n)` goes through flate2/miniz_oxide and another miniz_oxide build can emit different DEFLATE blocks —
pin Chromium's versions and prove it with a hash fixture.

### 3.2 JPEG quality does not port

Chrome: `ComputeJpegQuality` = `static_cast<int>(quality*100 + 0.5)` (default 92), `4:2:0` unless
`quality==100` which forces `k444`, alpha blended on **black** (`kBlendOnBlack`)
([image_encoder.cc](https://chromium.googlesource.com/chromium/src/+/main/third_party/blink/renderer/platform/image-encoders/image_encoder.cc),
[SkJpegEncoder.h](https://skia.googlesource.com/skia/+/main/include/encode/SkJpegEncoder.h): `fDownsample = k420`).
`image`: IJG table scaling (`scale<50 ? 5000/scale : 200-2*scale`), all components `h:1 v:1` — **always
4:4:4**, baseline SOF0 only ([encoder.rs](https://docs.rs/image/0.25.10/src/image/codecs/jpeg/encoder.rs.html)).
So the same slider value gives a different quantisation table *and* no subsampling: Rust files are larger and
edges differ; byte-identical is impossible with a pure-Rust encoder. Guazzo pre-fills white before `toBlob`
(`app/src/main.ts` `runExport`), so Chrome's black blend never triggers — composite on white yourself.

### 3.3 WebP

`image` encodes **lossless only**, with no quality parameter ("If you need lossy encoding, you'll have to use
libwebp", [encoder.rs](https://docs.rs/image/0.25.10/src/image/codecs/webp/encoder.rs.html)). Chrome's
`toBlob("image/webp", q)` is lossy for `q<1.0` and lossless only at `q==1.0` (`ComputeWebpOptions`). Guazzo's
"webp (lossy)" export has **no pure-Rust equivalent**: keep the WebView2 path for WebP, or add `webp` 0.3.1
(libwebp-sys, C) pinned to libwebp ≥ 1.3.2 for the 2023 Huffman-table fix.

### 3.4 Not byte-identical, plainly

JPEG (never), lossy WebP (no encoder), and any export whose source had an ICC profile (dropped by both stacks,
but the *pixels* already differ if decode colour-managed). PNG alone can be byte-identical.

## 4. TIFF: what `tiff.ts` does vs what `tiff` covers

Guazzo has **no TIFF export** (`ExportFormat = png | jpeg | webp | psd`, `app/src/ui/exportdlg.ts:9`), so only
decode matters; `MIME_EXT`'s `image/tiff → tif` is dead code.

| capability | `app/src/engine/tiff.ts` | `tiff` 0.11.3 |
|---|---|---|
| byte order | II/MM | II/MM |
| BigTIFF | throws "BigTIFF is not supported" (`:210`) | yes ([mod.rs](https://docs.rs/tiff/0.11.3/src/tiff/decoder/mod.rs.html)) |
| layout | strips only (tags 273/278/279) | strips + tiles ([image.rs](https://docs.rs/tiff/0.11.3/src/tiff/decoder/image.rs.html)) |
| compression | None(1), LZW(5), PackBits(32773) | + Deflate, Fax4, JPEG, ZSTD, WebP |
| bit depth | 8 only (`:228`) | 8/16/32/64 + float |
| photometric | 0/1/2/3 + `samples>=3 ? RGB` fallback, unvalidated | BlackIsZero, WhiteIsZero, RGB, CMYK, CMYKA; RGBPalette/YCbCr/CIELab/ItuLab/Mask not decoded |
| planar / predictor / orientation | 1 / 2 / 1 only (`:235`, `:238`) | all, plus FloatingPoint predictor |
| multi-page | no | yes |
| limits | `MAX_DIM`/`MAX_PIXELS`/`TIFF_PIXEL_BUDGET` | 256 MiB buffer, 1 MiB IFD ([mod.rs](https://docs.rs/tiff/0.11.3/src/tiff/decoder/mod.rs.html)) |

Port consequence: a `tiff`-backed reader **accepts more files** (deflate, tiles, BigTIFF, 16-bit,
JPEG-in-TIFF) — a feature, but it changes what imports, and 16-bit needs downconversion. Its `Limits` default
(256 MiB) matches Guazzo's own 64 MP budget (256 MiB RGBA), so set both explicitly rather than inherit either.

Fix regardless of the port: `tiff.ts` never validates `PhotometricInterpretation`, so CMYK (5) and YCbCr (6)
fall into the `samples >= 3` branch and come back as "RGBA" with K read as alpha (`decodeTiff`). A one-line
guard that throws on unhandled photometric values prevents silent data corruption today.

## 5. 16-bit, CMYK, ICC

`image` exposes depth as separate `DynamicImage` variants (`ImageRgb8/16`, `ImageRgba8/16`, `Luma8/16`,
`Rgb32F`, `Rgba32F`) and `ExtendedColorType::{Cmyk8, Cmyk16}` (4 bytes/px) for encoder input
([color.rs](https://docs.rs/image/0.25.10/src/image/color.rs.html)). Decoded CMYK **TIFF** becomes RGB inside
`image` via `((255-c) * (1 - k/255)) as u8` — a truncating float cast, so it can sit 1 LSB below Skia's
rounded `(c*k+127)/255` ([tiff.rs](https://docs.rs/image/0.25.10/src/image/codecs/tiff.rs.html)); 16-bit CMYK
maps to `Rgb16`. ICC: only bytes move (`icc_profile()` / `set_icc_profile()`); `moxcms` serves CICP/HDR
metadata only ([cicp.rs](https://docs.rs/image/0.25.10/src/image/metadata/cicp.rs.html)). Chrome is the
opposite: Blink decodes with `SkColorSpace::MakeSRGB()` when no profile is embedded and builds a decode-time
transform when one is
([image_decoder.cc](https://chromium.googlesource.com/chromium/src/+/main/third_party/blink/renderer/platform/image-decoders/image_decoder.cc)).
So a Display-P3 or Adobe RGB JPEG reaches Guazzo already converted, and a Rust import that ignores the profile
shifts colours: it must convert (`lcms2`) or warn on non-sRGB. Fix on import: 16→8 (`(v + 128) / 257` is the
common rounding — **verify against Skia**), CMYK→RGB as above, CMYKA→RGB dropping K-aware alpha;
YCbCr-in-TIFF stays undecoded (no crate covers it).

## 6. Performance, memory, limits

Decode lands in one contiguous buffer: `w*h*4` for RGBA8. `image`'s default `Limits` cap `max_alloc` at
**512 MiB** and are *non-strict* ("some decoders may ignore it"), while `max_image_width/height` are strict and
unlimited; `ImageReader::decode` applies `Limits` and reserves `decoder.total_bytes()`
([limits.rs](https://docs.rs/image/0.25.10/src/image/io/limits.rs.html)). 16384×16384 RGBA8 is 1 GiB — rejected
by default; Guazzo's 64 MP (≈256 MiB) fits, but set limits explicitly. 30k×30k (the forward-looking target in
`wasm.md`) is 900 Mpx = 3.6 GiB, and the browser cannot do it today either: Blink caps a canvas at
`32768*8192` = 268,435,456 CSS px of area and 65535 px/side
([canvas_rendering_context_host.cc](https://chromium.googlesource.com/chromium/src/+/main/third_party/blink/renderer/core/html/canvas/canvas_rendering_context_host.cc)).
So don't build the port as "one canvas-sized buffer": `tiff` decodes per strip/tile, PNG and WebP stream
row-wise, JPEG is the exception (zune needs the whole encoded buffer). Zero-copy: `ImageReader::into_decoder()`
+ `ImageDecoder::read_image(&mut buf)` decodes into your own allocation instead of `DynamicImage`; budget one
RGBA→BGRA swizzle pass on Windows. EXIF orientation is **not** applied by `image` — `orientation()` reports it,
`DynamicImage::apply_orientation()` applies it
([dynimage.rs](https://docs.rs/image/0.25.10/src/image/images/dynimage.rs.html)); browsers do it because
`image-orientation` starts at `from-image` ([CSS Images 3](https://drafts.csswg.org/css-images-3/#the-image-orientation)),
so forgetting it rotates every portrait phone photo; a 90° rotation needs a second buffer — apply before tiling.

## 7. Semantic traps

- **Premultiplied alpha.** A canvas stores premultiplied pixels and `getImageData` un-premultiplies, so today's
  import already loses 1–2 LSB there; `image` gives straight alpha — the diff floor is that round-trip.
- **Colour profile stripping.** Chrome's canvas path ends in sRGB; a Rust import that ignores iCCP is a
  different colour pipeline, not a different decoder (§5).
- **Gamma.** `gAMA`/`cHRM` are honoured by Chrome's colour management and ignored by `image`.
- **Orientation.** Not applied by `image`, applied by browsers (§6); orient before crop/scale.
- **Animated frames.** GIF/WebP/APNG: take frame 0 for a one-shot import; `GifDecoder` composites, the raw
  `gif` crate does not.
- **Truncated files.** Chrome paints what it has; zune has strict/lenient modes and partial-scan reporting
  (J6/J8), `image` surfaces an error. Decide the product behaviour instead of inheriting it.
- **Decompression bombs.** Chrome caps canvas area (268 MP); `image`'s 512 MiB is non-strict and several
  decoders ignore `max_alloc`. Guazzo's `MAX_DIM`/`MAX_PIXELS` header check is the real guard — keep it before
  decode, in Rust too.
- **16-bit round-trips.** Import → downconvert → edit → export 8-bit is lossy by design; never pretend otherwise.

## 8. Recommendation

Exact crates (the workspace has no image deps yet, `app/rust/Cargo.toml`):

```toml
image = { version = "0.25.10", default-features = false,
          features = ["png", "jpeg", "gif", "bmp", "tiff", "webp"] }
png = "0.18.1"          # direct dep: deterministic export needs the encoder API
zune-jpeg = "0.5.15"    # pin the minor: parity changes land here (see #503)
image-webp = "0.2.4"    # decode only
gif = "0.14.2"
tiff = "0.11.3"
```

Do not add `jpeg-decoder` (stb IDCT), `ravif`/`avif-native` (unused C), or `libwebp-sys` unless lossy WebP
export must happen in Rust — then `webp = "0.3.1"` with libwebp ≥ 1.3.2. Keep TIFF export out of scope; there
is no exporter to port.

Test strategy — the browser is the oracle, so capture it:

1. **Fixture corpus**, one file per behaviour: PNG 8/16-bit, palette+tRNS, interlaced; JPEG 4:4:4, 4:2:0,
   progressive, CMYK, YCCK, EXIF orientations 1–8, arithmetic-coded, truncated; WebP lossy/lossless/alpha/
   animated; GIF disposal 0/1/2/3; BMP RLE4/RLE8/bitfields/top-down/16-bit; TIFF strips/tiles/deflate/CMYK.
2. **Oracle**: a hidden WebView2 page loads each fixture, `createImageBitmap` → OffscreenCanvas →
   `getImageData`, and exports `{sha256, per-channel histogram}` as JSON, committed.
3. **Rust harness** decodes to RGBA8, applies the same orientation policy, emits the same JSON.
4. **Metrics, not pass/fail**: exact-pixel %, max and mean |Δ| per channel, and SSIM to catch IDCT banding that
   averages hide.
5. **Budgets**: PNG, lossless WebP, BMP, GIF, 8-bit TIFF = 100 % exact. JPEG ≥ 99.9 % within ±1 and 100 %
   within ±2, exact-% recorded per zune version so upgrades are gated. Lossy WebP gets a budget from
   `image-webp`'s 90 % floor ([#146](https://github.com/image-rs/image-webp/issues/146)) until proven tighter.
6. **Encoder tests**: PNG sha256 equality vs `toBlob` on the same RGBA buffer (§3.1), plus a quality-curve table
   mapping Guazzo's 0–100 to `image`'s encoder by matching browser file size and SSIM at `{10, 50, 80, 92, 95, 100}`.
7. **Robustness**: run truncated/corrupt fixtures through both stacks; assert Rust returns `Err` (no panic, no
   garbage) with decode-time limits set.

Five bullets:

- `image` 0.25.10 covers all six Guazzo formats in pure Rust; the only C in the tree is AVIF, off by default and
  unused.
- PNG is exact on decode and the one format where byte-identical encode vs `toBlob` is realistic, because Chrome
  ships the same `png` 0.18.1 with `DeflateCompression::Level(1)` + `Filter::Up`.
- JPEG is the parity sore spot: zune-jpeg still has open IDCT/YCbCr/fancy-upsampling gaps against libjpeg-turbo
  (#503 J2/J3/J5) and `image` cannot emit 4:2:0, so pixels and bytes both differ.
- Lossy WebP cannot be encoded in pure Rust at all — only lossless — so Guazzo's lossy WebP export needs libwebp
  or a temporary WebView2 path.
- TIFF should become a `tiff` 0.11.3-backed shim (BigTIFF, tiles, deflate, 16-bit all gained), with the
  `tiff.ts` CMYK/YCbCr silent-misdecode guarded now.

Three riskiest unknowns:

1. **How visible the zune-jpeg gaps are on Guazzo's real photos.** #503 counts failing web tests, not per-pixel
   error; only the fixture corpus can say whether ±1 LSB on chroma edges is invisible or a support ticket.
2. **Whether byte-identical PNG survives dependency drift.** flate2/miniz_oxide version selection decides the
   DEFLATE bytes; the recipe is right, reproducibility across targets and CI is unproven until a hash fixture
   runs everywhere.
3. **Non-sRGB and 16-bit imports.** Chrome colour-manages before Guazzo sees a pixel; a Rust import that ignores
   ICC either shifts colours silently or needs a new ICC dependency and a policy decision that has not been made.
