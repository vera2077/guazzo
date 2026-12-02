# Guazzo — Rust rewrite

A native Rust implementation of the Guazzo 1.18.14 offline image editor, built on
`egui`/`eframe` with a pure-Rust imaging core. The TypeScript app in `../src` remains
the reference implementation and oracle until parity is signed off.

![Native app](docs/native-app.png)

![Tab overview](docs/tab-overview.png)

## Run

```bash
cd app/rust
cargo run -p guazzo-app
```

Requirements: Rust 1.85+, a working GPU/OpenGL driver for eframe. The app is fully
offline; it makes no network requests.

### Platform data

Autosave uses the platform data directory:

| OS | Path |
| --- | --- |
| Windows | `%LOCALAPPDATA%\Guazzo\autosave-v2.bin` |
| macOS | `~/Library/Application Support/Guazzo/autosave-v2.bin` |
| Linux/BSD | `$XDG_DATA_HOME/guazzo/autosave-v2.bin`, else `~/.local/share/guazzo/autosave-v2.bin` |

`GUAZZO_AUTOSAVE_DIR` overrides the directory. Linux builds need the usual
winit/eframe system libraries (`libxkbcommon`, Wayland or X11, and an OpenGL
driver); macOS and Linux bundle/signing is not produced yet.

## What works

- Tiled 8-bit sRGB document model, 27 blend modes, layer groups/masks/clipping,
  composite, flatten, history/undo/redo, project save/load, autosave v1/v2.
- Painting, erasing, fill, dodge/burn, sponge, smudge, clone, red-eye, heal,
  selections (rect/ellipse/lasso/wand), selection morphology, shapes, gradients,
  patterns, transforms, perspective crop, smart objects.
- All 17 adjustment kinds with controls (brightness/contrast, levels, curves,
  exposure, vibrance, hue/sat, colour balance, black & white, photo filter,
  invert, posterize, threshold, desaturate, gradient map, channel mixer,
  selective colour, colour lookup/LUT),
  filters (all 30 in a grouped menu with parameter dialogs — Blur, Sharpen,
  Noise, Distort, Stylize, Render, Pixelate, Other),
  layer effects (drop/inner shadow, outer/inner glow, stroke, colour/gradient overlay, bevel).
- Formats: project `.guazzo.json`, TIFF read, PNG/JPEG/GIF/BMP/WebP read,
  PNG/JPEG/WebP export, basic PSD/PSB read and write (pixel layers, groups, masks, live text with per-run size/colour/font/decorations, 15 live adjustment kinds (incl. hue/sat bands) + colour lookup (unsupported kinds flatten), solid fill layers and live linear/radial gradient fills (pattern/masked fills flatten), layer effects (shadow/inner shadow, stroke, outer/inner glow, colour/gradient overlay, bevel), embedded smart-object sources round-trip,
  opacity/visibility/blend, raster masks).
- Native UI: New Document dialog with presets and white/transparent background; undoable selection changes; menu bar, toolbar, layers/history panels, text layers (create/edit, installed-font family picker + Load font… for TTF/OTF/WOFF/WOFF2, bold/italic/underline/strike, wrapped boxes, per-run rich editor with per-run font/size/colour/emphasis and rich raster),
  selection-aware edits, zoom/pan, clipboard cut/copy/paste with whole-canvas and merged copy, image/canvas resize,
  rotate/flip/crop/trim, duplicate/merge-down/flatten layers, new group/group layers/ungroup with nested rows and move into/out via row context menu or drag (drop on a group to nest, on a row to reorder), undoable layer visibility/lock/blend/opacity, smart-object convert/rasterize/replace-contents and rasterize type, layer masks (paint to hide, eraser to reveal, overlay view), crop tool, gradient tool, shape tool (Shift constrains rectangles/ellipses and lines), perspective crop, pen path selections, live adjustment layers with preview while editing, layer effects (drop/inner shadow, outer/inner glow, stroke, colour/gradient overlay, bevel), retouch tools, move, pattern stamp, colour replace, background eraser, magic eraser, quick selection, polygonal lasso, magnetic lasso, pencil, mixer, sampler, count, ruler, notes, patch, tabs with per-tab state, multi-tab autosave restore,
  drag-and-drop open (project, PSD, PNG/JPEG/GIF/BMP/WebP), Quick Mask
  (Q — paint the selection itself with a rubylith overlay), and a tab overview
  (Ctrl+Tab or the Overview button) with cached thumbnails for every open tab.

![Quick Mask](docs/quick-mask.png)

![Filter gallery](docs/filter-gallery.png)

![Text font picker](docs/font-picker.png)

## Cross-platform check

`./check-platforms.sh` type-checks the native app for x86_64 Linux and macOS
from the Windows host (`rustup target add x86_64-unknown-linux-gnu
x86_64-apple-darwin`). It proves the code and dependency graph compile; runtime
bundles still need the real OS. The Windows resource embed is skipped for
non-Windows targets.

## Package

The native binary embeds the Guazzo icon and version metadata on Windows and
does not open a console in release builds.

```powershell
powershell -ExecutionPolicy Bypass -File package-windows.ps1
# dist\Guazzo-<version>-windows-x64.zip
```

```bash
./package-macos.sh   # dist/Guazzo-<version>-macos-<arch>.tar.gz (run on macOS)
./package-linux.sh   # dist/Guazzo-<version>-linux-<arch>.tar.gz (run on Linux)
```

The Windows portable ZIP is built and launched in this environment. The macOS
and Linux scripts are syntax-checked but must be run on their target OS; they
produce unsigned development bundles, not notarized/signed installers.

## Not yet at parity

Per-character caret/range IME editing, PSD text warp and pattern fills,
signed/notarized installers and macOS/Linux bundle polish, accessibility/HiDPI
polish, and broader browser UI/tool/format-writer recording before the
TypeScript app can be retired. The whole-app harness and PSD bezier geometry
round-trip are already verified.

## Layout

```
rust/
  guazzo-core/    document, tiles, mask, compositor, history, all pixel operations
  guazzo-format/  codecs, PSD, project/autosave formats
  guazzo-app/     native egui application
  blend-rs/       the one rust-anything recorded unit (3326/3326 cases)
  research/       primary-source reports (egui, PSD, codecs, text, wasm)
```

## Verify

```bash
cargo test --workspace
cargo clippy -p guazzo-core -p guazzo-format -p guazzo-app --all-targets -- -D warnings
rust-anything diff blend-rs   # 3326/3326
```
