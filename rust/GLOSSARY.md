# Guazzo → Rust: glossary

The original's domain terms, what they mean, and the Rust name. Add to this as units land; every
unit must use the same word for the same thing.

| Term | Meaning in Guazzo | Rust name |
|---|---|---|
| Document | The open image: size, resolution, layer tree, revision, metadata. Owns history and is the unit of undo. | `Document` |
| Layer | A node in the layer tree. Kinds: raster, group, text, colour fill, gradient fill, pattern fill, adjustment, smart object. | `Layer`, `LayerKind` |
| Layer tree | Ordered tree; groups contain children, raster layers own a grid. Order is bottom-to-top. | `Vec<Layer>`, `children` |
| TileGrid | Sparse 256×256 tile buffer backing a raster layer. Only painted tiles allocate memory. | `TileGrid` |
| Tile | One 256×256 RGBA buffer, straight (non-premultiplied) alpha, row-major, plus a version stamp. | `Tile` |
| Tile version | Counter bumped on every mutation; compositors skip clean tiles. | `version: u32` |
| Allocation | A tile that exists in the grid; freshly allocated tiles are transparent. | `Option<Tile>` |
| Revision | Document-level counter derived from writes; used for dirty checks and cache keys. | `revision: u64` |
| Stamp | Hash of (tile index, version) over allocated tiles, used as a cache key. | `TileGrid::stamp` |
| SelectionMask | 8-bit coverage mask with bounds; 0 = unselected, 255 = selected. | `SelectionMask` |
| Selection | The active `SelectionMask`, or none (whole canvas). | `Option<SelectionMask>` |
| Layer mask | Per-pixel grayscale opacity attached to a layer; 0 hides, 255 shows. | `Mask` |
| Mask bake | Permanently multiplying a layer mask into its pixels and removing the mask. | `bake_layer_mask` |
| Composite | Blend the layer tree into one straight-RGBA buffer for a rect. | `composite_rect` |
| Flatten | Replace the tree with one raster layer containing the composite. | `flatten` |
| Merge down | Composite a layer into the layer below and remove it. | `merge_layer_into` |
| Blend mode | One of 27 Porter-Duff/Photoshop-style modes (`normal`, `multiply`, `screen`, …). | `BlendMode` |
| Pass-through | Group blend mode that lets children blend with what is below the group. | `BlendMode::PassThrough` |
| Clipping mask | Layer clipped to the alpha of the layer below. | `clipping: bool` |
| Adjustment layer | Non-destructive adjustment applied during compositing. | `LayerKind::Adjustment`, `AdjustmentSpec` |
| Adjustment spec | The parameters of an adjustment (brightness, levels, curves, HSL, …). | `AdjustmentSpec` |
| Effect | Layer style: drop shadow, inner shadow, outer/inner glow, stroke, bevel, colour overlay. | `Effect`, `LayerEffects` |
| Effect bake | Rasterising layer effects into pixels (for PSD import or flatten). | `effects_bake` |
| Smart object | Embedded image/layer with a non-destructive transform. | `SmartObject` |
| Placed layer | A smart object placed on the canvas with a transform. | `PlacedLayer` |
| Text layer | Layer whose pixels come from shaped text runs. | `LayerKind::Text`, `TextSpec` |
| Text run | A contiguous span of text with one font, size, colour and style. | `TextRun` |
| Text map | Per-pixel coverage bitmap produced from shaped text. | `TextMap` |
| Brush settings | Size, hardness, opacity, flow, spacing, pressure dynamics. | `BrushSettings` |
| Dab | One stamp of the brush along a stroke. | `Dab` |
| Stroke session | One pointer-down..pointer-up edit, coalesced into a single undo step. | `StrokeSession` |
| History | Undo/redo stack of document snapshots or deltas. | `History` |
| Snapshot | A copy of the document state used for undo. | `Snapshot` |
| Image ops | Canvas-wide operations: crop, resize, rotate, flip, canvas size, resample. | `imageops` module |
| Resample | Kernel-filtered resize (nearest, bilinear, bicubic, Lanczos). | `Resample` |
| LUT | Colour lookup table, `.cube` files. | `LookupTable` |
| Project file | `.guazzo.json`: JSON document with base64/tiled pixel payloads. | `ProjectFile` |
| Autosave | v2 binary snapshot written to OPFS/local app data. | `Autosave` |
| PSD | Photoshop document; import maps ag-psd objects, export writes them. | `psd` module |
| PSD record | A tagged PSD section (layer info, effects, text engine data, …). | `PsdRecord` |
| Import report | Warnings collected while importing a file (unsupported features, clamped values). | `ImportReport` |
| Export limit | Predicate refusing exports that exceed a size/pixel budget. | `export_refusal` |
| Doc meta | Canvas presets, DPI, paper sizes, format sniffing, size limits. | `DocMeta` |
| Colour mode | 8-bit sRGB only; RGB/RGBA/grayscale are inputs, compositing is RGBA. | `ColorMode` |
| Straight alpha | RGB is not premultiplied by alpha; compositing premultiplies internally. | `straight` |
| Premultiplied | RGB already multiplied by alpha, used inside blend maths only. | `premultiplied` |
| Coverage | 0–255 mask value; `coverage/255` is the alpha factor. | `coverage` |
| Feather | Soften a selection edge over a radius. | `feather` |
| Grow / contract | Expand or shrink a selection by N pixels. | `grow`, `contract` |
| Magic wand | Flood-fill selection by colour similarity. | `magic_wand` |
| Tolerance | Colour distance threshold for flood/wand. | `tolerance` |
| Contiguous | Whether flood selection spreads through connected pixels only. | `contiguous` |
| Anti-alias | Fractional edge coverage when rasterising shapes/selections. | `antialias` |
| Marching ants | Animated selection outline in the UI. | `selection_outline` |
| Canvas | The document's pixel area, distinct from the window viewport. | `canvas` |
| Viewport | Visible region, zoom and pan. | `Viewport` |
| Zoom / pan | View transform, not a document edit. | `zoom`, `pan` |
| HiDPI | Device pixel ratio scaling for the window. | `scale_factor` |
