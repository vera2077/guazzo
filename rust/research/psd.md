# PSD/PSB I/O from Rust — port research for Guazzo

Scope: can we replace the vendored [`ag-psd`](../../vendor/ag-psd-bundle.js) 34.2.1 bridge with Rust, keeping Guazzo's current semantics (8-bit RGB, real layer tree, baked masks, live text/effects/fills/adjustments). Every claim below links to the primary source; local Guazzo sources are linked relative to this file.

**Bottom line:** the [`psd`](https://crates.io/crates/psd) crate is read-only and, of the additional layer-info keys, parses only `luni`/`lsct`, so it cannot read Guazzo's text, effects, vector fills or masks, and cannot write at all. The only Rust code with matching semantics is the [`ag-psd` Rust port](https://github.com/Vasyanator/ag-psd-rs), which reads and writes PSD/PSB including `TySh`, `lmfx`, `vscg` and masks — but it is young (0.3.0, 9 stars, 43% docs, largely Russian comments). Recommendation: adopt it as the codec, and budget the risk on **write-path fidelity in Photoshop**, not on parsing.

## 1. The `psd` crate (0.3.5, read-only)

[`psd` 0.3.5](https://crates.io/crates/psd) (MIT/Apache-2.0, 248k downloads, 0.3.5 still latest since 2024-01-04, last commit 2025-01-31, 33 open issues) is a from-scratch parser whose README says the author implemented "as much of the PSD spec as I needed" ([repo](https://github.com/chinedufn/psd)).

### API shape

| Item | Signature / note |
|---|---|
| Parse | `Psd::from_bytes(bytes: &[u8]) -> Result<Psd, PsdError>` — whole buffer in, no streaming ([docs](https://docs.rs/psd/0.3.5/psd/struct.Psd.html)) |
| Header | `width()`, `height()`, `depth() -> PsdDepth`, `color_mode() -> ColorMode` |
| Layers | `layers() -> &Vec<PsdLayer>`; index 0 is the **bottom** layer ([`src/lib.rs:150`](https://github.com/chinedufn/psd/blob/master/src/lib.rs#L150), `layer_by_idx` docs) |
| Groups | `groups() -> &HashMap<u32, PsdGroup>`, `group_ids_in_order()`, `get_group_sub_layers(&u32)`, `group_id()` on each layer |
| Pixels | `PsdLayer::rgba() -> Vec<u8>`, `Psd::rgba()` (composite), `flatten_layers_rgba(filter)` |
| Channels | `PsdLayer` derefs to `LayerProperties`: `name()`, `visible()`, `opacity()`, `is_clipping_mask()`, `blend_mode()`, `layer_top/left/bottom/right() -> i32`, `psd_width/height` ([docs](https://docs.rs/psd/0.3.5/psd/struct.PsdLayer.html)) |
| Resources | `resources() -> &Vec<ImageResource>`, `compression()` |

There is no public `LayerInfo` or additional-info model: `mod sections;` is private ([`src/lib.rs:38`](https://github.com/chinedufn/psd/blob/master/src/lib.rs#L38)), so parsed records are reachable only through the flattened layer/group views — and the additional-info list itself is reduced to the two keys above.

### Read support: what actually survives

The parser walks the header, color-mode data, image resources, the layer-and-mask block and the composite image; anything else it meets in a layer's additional-layer-info list is skipped. The dispatch matches exactly two keys:

- `luni` → unicode name, `lsct` → section divider/group ([`layer_and_mask_information_section/mod.rs:20-23, 435-453`](https://github.com/chinedufn/psd/blob/master/src/sections/layer_and_mask_information_section/mod.rs#L435-L453)). Everything else hits `// TODO: Skipping other keys until we implement parsing for them` (same file, 449-451).
- Therefore **no** `lyid`, `lclr`, `shmd`, `fxrp`/`lmfx`/`lfx2` (layer effects), `TySh` (live text), `SoLd`/`PlLd` (smart objects), no adjustment records (`brit`, `levl`, `curv`, `hue2`, …), no vector fills (`vscg`/`vmsk`).
- Layer mask data is discarded outright: `// We do not currently use the layer mask data, skip it` at [mod.rs:397-399](https://github.com/chinedufn/psd/blob/master/src/sections/layer_and_mask_information_section/mod.rs#L397-L399); the blending ranges are skipped too (401-403).

So the tree Guazzo needs (groups yes, masks no, effects no, text no, adjustments no, fills no) comes back as names + rects + blend keys + opacity + a group id. That alone rules it out as the import path.

### Depth, color, compression

- Header parses 1/8/16/32 bpc ([`file_header_section.rs:220-240`](https://github.com/chinedufn/psd/blob/master/src/sections/file_header_section.rs#L220-L240)), but the composite decoder rejects anything but 8/16: `"Only 8 and 16 bit depths are supported at the moment. If you'd like to see 1 and 32 bit depths supported - please open an issue."` ([`image_data_section.rs:9-13`](https://github.com/chinedufn/psd/blob/master/src/sections/image_data_section.rs#L9-L13)).
- 16-bit is only half-implemented: the composite down-conversion halves/truncates the **red** plane and leaves green/blue/alpha full-length, so 16-bit RGB is corrupted ([`image_data_section.rs:101-115`](https://github.com/chinedufn/psd/blob/master/src/sections/image_data_section.rs#L101-L115)). Layer channels have no depth handling at all — every byte is treated as an 8-bit sample ([`psd_channel.rs:118-139`](https://github.com/chinedufn/psd/blob/master/src/psd_channel.rs#L118-L139)).
- Color modes exist as an enum (Bitmap/Grayscale/Indexed/RGB/CMYK/Multichannel/Duotone/Lab) but there is **no conversion code**: `generate_rgba` maps channel 0/1/2 to R/G/B and a 4th channel to alpha, so CMYK renders as RGB(C,M,Y) with K as alpha, and Lab/Indexed are equally wrong ([`psd_channel.rs:37-84`](https://github.com/chinedufn/psd/blob/master/src/psd_channel.rs#L37-L84)).
- Compression is Raw or RLE only. ZIP channel data hits `unimplemented!("Zip compression currently unsupported")` at [mod.rs:290](https://github.com/chinedufn/psd/blob/master/src/sections/layer_and_mask_information_section/mod.rs#L290) — a **panic**, reported in [#68](https://github.com/chinedufn/psd/issues/68) (2026-05-06, `psd-0.3.5` backtrace, files from Pixel Studio Pro).
- The composite slice is trusted without a bounds check against the buffer; a crafted file panics with `range end index out of range` ([#70](https://github.com/chinedufn/psd/issues/70), 2026-06-21, DoS). Other open panics: layer channel index for a 6016×4016 document ([#57](https://github.com/chinedufn/psd/issues/57)), layers partly outside canvas ([#43](https://github.com/chinedufn/psd/issues/43)), `i32 as usize` overflow ([#45](https://github.com/chinedufn/psd/issues/45)).

### PSB, blending, memory

- PSB is explicitly out: "We do not currently support PSB since the original authors didn't need it, but adding support should be trivial. If you'd like to support PSB please open an issue." ([`src/lib.rs:64-65`](https://github.com/chinedufn/psd/blob/master/src/lib.rs#L64-L65)). That means 64-bit channel lengths, 64-bit ALI lengths and `8B64` signatures are all absent.
- `BlendMode` has the full 28-variant list and `src/blend.rs` implements the math, but the enum is not re-exported, so callers cannot name or compare it ([#59](https://github.com/chinedufn/psd/issues/59), open).
- Memory is `layers × document pixels × 4`: `generate_rgba()` allocates a full-canvas RGBA buffer per layer regardless of layer bounds (`rgba_len = psd_width*psd_height*4`, [`psd_channel.rs:37-40`](https://github.com/chinedufn/psd/blob/master/src/psd_channel.rs#L37-L40)) and `flatten_layers_rgba` keeps one per layer ([`render.rs:7-13, 30-52`](https://github.com/chinedufn/psd/blob/master/src/render.rs#L7-L52)). There is no documented limit; Guazzo's own 768 MB budget ([`psd.ts:31`](../../src/engine/psd.ts#L31)) would have to be enforced by the caller.

### Write support: none

The author states it plainly in [#61 "Ability to save PSD's"](https://github.com/chinedufn/psd/issues/61) (open, 2024-08-21): "Right now the `psd` crate only supports deserializing a PSD from bytes. It does not currently support writing PSD bytes to a file." The WIP PR [#63 "Implement PSD write support"](https://github.com/chinedufn/psd/issues/63) (open since 2024-08-30) says "the layer and mask information is still incomplete". No writer exists in 0.3.5.

## 2. Alternatives

| Option | Read fidelity vs Guazzo | Write fidelity | Effort / risk |
|---|---|---|---|
| [`ag-psd` Rust port 0.3.0](https://github.com/Vasyanator/ag-psd-rs) | Closest: same library design, reads all upstream fixtures except CMYK; `TySh`, `lmfx`/`lrFX`/`lfxs`, `vscg`, masks, `lsct`, `lyid`, `shmd`, adjustments ([docs](https://docs.rs/ag-psd/0.3.0/ag_psd/)) | 8/16/32-bit RGB PSD/PSB incl. layer masks; a `TySh` writer is present but untested by Guazzo. Stubs: `Grad`/`Ptrn` vector content, `vstk` stroke units, `SoLd` FX subtree, `linked_files`, `Txt2` | Lowest. Integrate + verify; ~33k LOC to trust, 9 stars, 43% docs, Russian comments |
| [`ffpsd` 0.4.7](https://github.com/EnergyFlexus/ffpsd) | Raster layers, groups, pixel masks, blend/clip/opacity; **no text/effects/smart-object semantics**, only raw tagged blocks | Same subset; preserves unknown blocks byte-for-byte | C++ build (CMake, Ninja, vendored libs); would force Guazzo to rasterise text/effects, losing editability |
| [`psd-sys`](https://github.com/weqeqq/psd-sys) / [`psd-rs`](https://crates.io/crates/psd-rs) over [`psd_sdk`](https://github.com/MolecularMatters/psd_sdk) | Good decode (groups, masks, 8/16/32-bit, smart objects) but no effect/text objects exposed | Export API is a flat model (`ExportLayer` = rect/name/4 channels) — **no groups, masks, blend modes, opacity, clipping, effects, text** ([`PsdExportLayer.h`](https://github.com/MolecularMatters/psd_sdk/blob/master/src/Psd/PsdExportLayer.h)) | `psd-rs` is write-only (`Document::new/push/save`, docs.rs build failed); `psd-sys` git-clones C++ at build time |
| [`psd-tools` 1.27.0](https://pypi.org/project/psd-tools/) via PyO3 | Good structure read, limited compositing; cannot edit type/shape/smart objects or text ([PyPI](https://pypi.org/project/psd-tools/)) | Low-level structure, not live text/effects | Ships CPython + NumPy + PIL; still no authoring of what Guazzo needs |
| [ag-psd on a JS engine / sidecar](https://github.com/Agamnentzar/ag-psd) | Exact parity (same code) | Exact parity | Adds QuickJS/Node to the Tauri build, object marshalling, ~1 MB+; a stopgap, not a port |
| Own parser/writer | Full control | Full control | ag-psd is ~22k LOC TS across a dozen files (`additionalInfo.ts` 6.3k, `descriptor.ts` 2.6k); a Guazzo subset is ~8-12k LOC Rust, 3-6 months, then forever chasing Photoshop quirks |

Rejected outright: [`pytoshop`](https://pypi.org/project/pytoshop/) (write-only, stale), [`zune-psd`](https://crates.io/crates/zune-psd) ("Simple PSD decoder", flat image only), [`libpsd`](https://github.com/TheNicker/libpsd) (C, no writer, no crates.io binding).

## 3. What Guazzo actually consumes and emits

Both directions build on ag-psd's **plain object model** — [`psd.ts`](../../src/engine/psd.ts) receives an already-parsed object (no ag-psd import), [`psdexport.ts`](../../src/engine/psdexport.ts) returns the object `writePsd()` expects. The parse call is [`main.ts:4394-4399`](../../src/main.ts#L4394-L4399) (`useImageData`, `totalMemoryLimit`), the write call [`main.ts:4744`](../../src/main.ts#L4744) (`generateThumbnail: false`). In the table, `:NNN` is a line in that column's file.

| Feature | Import (`psd.ts`) | Export (`psdexport.ts`) |
|---|---|---|
| Header guard | 26-byte `8BPS` check, height/width at 14/18 big-endian before ag-psd allocates (`:53-79`) | — |
| Budget | 768 MB, 2000 layers, `guardPsdBudget` sums `w*h*4` (`:31, :33, :1356-1394`) | caller-controlled flatten |
| Layer tree | groups as real nodes; `children[0]` is bottom (`:1394`) | `buildPsdLayer` emits `children` (`:783`) |
| Names/opacity/visibility/blend | read from ag-psd `name/opacity/hidden/blendMode` | mapped back by `psdBlendName` (`:47-49`) |
| Clipping | `c.clipping` → `layer.clipToBelow` (`:912, :939, :967, :989`) | written as real clipping byte ([`layerImage`](../../src/engine/psdexport.ts#L716), `:716`) |
| Masks | [`bakeMask`](../../src/engine/psd.ts#L333) multiplies alpha by mask red channel, then **discards the mask** (`:333-357`) | baked into alpha again (`maskAt/255`, RGB zeroed at alpha 0) |
| Layer effects | `normalizeLayerEffects(c.effects)` (`:1004`) | [`toAgEffects`](../../src/engine/effects.ts#L304) recipe, not baked ([`effects.ts:304-359`](../../src/engine/effects.ts#L304-L359)) |
| Text | [`importTextData`](../../src/engine/psd.ts#L1157) builds `TextLayerMeta`; refuses rotated/skewed, warp, text-on-path, vertical, too many runs (`:1167-1191`) | [`psdTextRecord`](../../src/engine/psdexport.ts#L658) writes live type: text, style, styleRuns, justification, identity transform, `orientation:"horizontal"`, `shapeType` point/box, `bounds` = box rect (`:658-713`) |
| Adjustments | [`importAdjustmentRecord`](../../src/engine/psd.ts#L618) maps invert, posterize, threshold, curves, brightness/contrast, photo filter, colour balance, black & white, levels, exposure, vibrance, hue/saturation with colorize + 6 bands (`:618-894`) | [`psdAdjustmentRecord`](../../src/engine/psdexport.ts#L317) writes the same subset (`:317`) |
| Vector fills | solid colour and linear/radial gradient with ≥2 stops, scale 100, no transparency stops (`:1430-1446`) | written as Photoshop colour-content layers when no mask and not a pattern ([`fillIsRepresentable`](../../src/engine/psdexport.ts#L624), `:624`) |
| Smart objects | **not imported**; admission `feature: "smart-object"` ([`:1010-1017`](../../src/engine/psd.ts#L1010-L1017)) | **not written anywhere** |
| 16-bit | >8 bpc admitted, "each sample is truncated to its high byte" (`:1403-1407`) | 8-bit only |
| PSB | not handled | not handled |
| Loss handling | `ImportReport` records avoided features ([`importreport.ts`](../../src/engine/importreport.ts)) | `psdLayerRepresentable` (`:871`), else one flattened composite (`:942-969`) |

The port must therefore support, at minimum: layer records with rects/opacity/flags/clipping; `luni`, `lsct` (with the pass-through key), `lyid` (stable ids), `lclr`, `shmd`, `fxrp`; real layer-mask data (or keep the current bake and accept the fidelity loss); `TySh` + Engine Data + descriptor parsing; `lmfx`/`lrFX`/`lfxs` descriptors; `vscg`/`vmsk`; adjustment descriptors (`brit`, `levl`, `curv`, `expA`, `vibA`, `hue2`, `blnc`, `blwh`, `phfl`, `post`, `thrs`, `nvrt`, `CgEd`); image resources; RLE and ZIP; 8/16-bit and PSB 64-bit lengths.

## 4. Writing: can anything here emit what we need?

Not today. `psd` 0.3.5 has no writer (#61, #63 above). `psd_sdk`'s exporter cannot express groups, masks, effects or text. `psd-tools` refuses to author type/shape/smart objects. `ffpsd` writes the same subset it reads and treats `TySh`/`lmfx`/`vscg` as opaque blobs — usable only if Guazzo rasterises those layers, which is a product regression. The only writer that already encodes Guazzo's exact object model is **ag-psd itself**, so a faithful writer means porting (or reusing) ag-psd's `psdWriter.ts` logic.

What a focused writer must get right, per the Adobe spec ([Additional Layer Information](https://www.adobe.com/devnet-apps/photoshop/fileformatashtml/#50577419_pgfId-28886), [Layer info](https://www.adobe.com/devnet-apps/photoshop/fileformatashtml/#50577409_75067)):

| Key | Purpose for Guazzo | Trap |
|---|---|---|
| `luni` | Unicode layer name (spec: "Unicode layer name (Photoshop 5.0)") | length prefix in UTF-16 code units, padded to 2/4 |
| `lyid` | stable layer id | Photoshop treats duplicates as corruption |
| `lsct` | group open/closed/bounding divider; pass-through blend key | type 3 divider **precedes** children; type 1/2 follows them |
| `lclr` | layer/sheet colour | enum byte |
| `shmd` | metadata/timeline block | Guazzo doesn't use it; preserve on read |
| `fxrp` | reference point for effects | floats, document space |
| `TySh` | live text ([spec](https://www.adobe.com/devnet-apps/photoshop/fileformatashtml/#50577409_70055)) | transform + text bounds vs box bounds; Engine Data must byte-match Photoshop's expectations |
| `SoLd`/`PlLd` | smart objects ([spec](https://www.adobe.com/devnet-apps/photoshop/fileformatashtml/#50577409_14192)) | Guazzo never writes these today — out of scope unless import is added |
| `lmfx` / `lrFX` / `lfxs` | layer effects / group effects | descriptor version 0, doubled units, `Pixels` vs `percent` |

Minimum writer pipeline: header → color-mode data → image resources → layer-and-mask section (layer info length rounded, records bottom-first, channel data RLE) → global mask info → image data with **white-matted** composite (see §6). 16-bit layers must go into global `Lr16` with `Mt16`, not the normal layer info ([ag-psd writer](https://github.com/Agamnentzar/ag-psd/blob/master/src/psdWriter.ts)).

## 5. Corpus and test strategy

No `.psd`/`.psb` exists anywhere in this repo (verified with `find` outside `node_modules`), so all coverage has to be brought in or generated.

1. **Oracle corpus**: ag-psd ships 166 PSD + 10 PSB, including per-feature pairs under [`test/read-write/`](https://github.com/Agamnentzar/ag-psd/tree/master/test/read-write) — `masks`, `effects`, `text`, `text-box`, `vectors`, `vector-and-mask`, `group-blend`, `adjustments`, `shapes`, `smart*`, `stroke*`, `psb2`, `werps`. These are the same files ag-psd-rs claims to parse, so they double as a port conformance suite. `psd_sdk`'s [Sample.psd](https://github.com/MolecularMatters/psd_sdk/blob/master/bin/Sample.psd) (11.3 MB) adds a large real-world file.
2. **Generate fixtures now, offline**: Node and the vendored bundle are already in `app/`, so a script can `readPsd`/`writePsd` from `app/vendor/ag-psd-bundle.js` and emit minimal PSDs per feature (1 group, 1 clipped layer, 1 mask, 1 TySh point text, 1 TySh box text, 1 drop shadow, 1 solid fill, 1 gradient, 1 levels layer, 1 16-bit doc, 1 PSB). No network, no crate installs.
3. **Semantic diff, not byte diff**: read a fixture with ag-psd (JS) and with the Rust codec, then compare a JSON snapshot: layer count/order, name, rect, blend key, opacity, clipping byte, mask rect+flags+default colour, `TySh` text + style runs + bounds, effect parameters, adjustment values, `vscg`. Byte equality is unattainable (RLE packing, resource order), and Photoshop does not require it.
4. **Round-trip gate**: fixture → Rust writer → ag-psd reader → snapshot must equal the original snapshot; then ag-psd writer → Rust reader. Also open every generated file with `psd-tools` as a second independent parser; Photoshop/WPS acceptance stays a manual matrix (text still editable, effects still live, no "some layers cannot be read" dialog).
5. **Fuzz the desyncer**: truncate/corrupt lengths at every section boundary; the Rust reader must return `Err`, never panic (contrast `psd` #68/#70).

## 6. Semantic traps

1. **Alpha is straight, the composite is white-matted.** Layer channels carry unpremultiplied alpha; the merged image is blended against white (`src*a + 255*(1-a)`) by ag-psd when writing ([psdWriter.ts](https://github.com/Agamnentzar/ag-psd/blob/master/src/psdWriter.ts), `getCompositeData`). Guazzo zeroes RGB where alpha is 0 when baking, so re-compositing must not re-multiply.
2. **Masks are not alpha.** Guazzo bakes them; a real PSD keeps a separate mask channel with `defaultColor` 0 or 255, a `disabled` flag and rect-relative positioning. If the port writes real masks, Guazzo's `bakeMask` step must be skipped or you lose the mask twice.
3. **Layer order is bottom-first**, and groups are split records: a type-3 bounding divider, then children bottom-first, then the group record (type 1/2). Any other ordering reads back as a corrupted tree.
4. **Pass-through lives in `lsct`, not in the blend key.** ag-psd writes the layer blend as `normal` and puts `pass` in the section-divider key; readers that only look at the 4-char blend key will silently turn pass-through groups into normal groups.
5. **Mask defaults are load-bearing**: `default color 0` hides, 255 reveals; `disabled`, `positionRelativeToLayer`, `fromVectorData`, and the 20-byte padding case all change rendering ([spec, layer mask data](https://www.adobe.com/devnet-apps/photoshop/fileformatashtml/#50577409_75067)).
6. **Text bounds vs box bounds**: `TySh` carries both a transform and `bounds`; Guazzo writes `bounds` = box rect so wrapping survives, and refuses rotated/skewed/warped/vertical text on import. Writing an identity transform with a box that disagrees with the text-engine layout makes Photoshop reflow or warn.
7. **Effect scale/units**: sizes and distances are pixels at document resolution; ag-psd emits `{units:"Pixels", value}` and Photoshop's descriptor stores unit floats (`#Pxl`, percent) that must match the layer's resolution. Effects on group layers travel in `lfxs`, not `lmfx`.
8. **Image resources come first and are length-framed**: resolution (1005), ICC (1039), thumbnail (1036). One wrong length desyncs the file; Guazzo writes with `generateThumbnail: false`.
9. **Big-endian everywhere**, and PSB swaps 32-bit lengths for 64-bit in channel data, layer-info/ALI lengths, and uses `8B64` signatures for large keys.
10. **Padding rules differ per record**: layer-info length rounded to 2 (ag-psd writes 4), Pascal names padded to 4, mask data padded to 4, ALI payload padded to 2 or 4 depending on key. Photoshop rejects files with errors here far more often than with wrong pixels.
11. **16-bit is a different file layout**, not just `u16` samples: layer data moves to `Lr16`, composite to `Mt16`; the `psd` crate gets this wrong even for reading.
12. **Clipping is intra-group**: the clipping byte only means "clip to the layer below inside the same group"; a clipped layer at group top has nothing to clip to.

## 7. Recommendation

Do **not** use `psd` for this port: it cannot read masks/text/effects/fills, cannot read PSB, corrupts CMYK and 16-bit, and cannot write. Use the [`ag-psd` Rust port](https://github.com/Vasyanator/ag-psd-rs) as the codec (it already models Guazzo's object shape) and spend the saved effort on write-path conformance. Budget: 1-2 weeks integration + snapshot harness; 3-6 weeks closing read gaps Guazzo exercises (mask flags, `lfxs`, `vscg` gradient details, `CgEd`); 4-8 weeks hardening the writer against Adobe's parser, with the option of upstreaming fixes. Risk concentrates in text and effects descriptors, not in pixel codecs. A from-scratch parser/writer is a 3-6 month project and should only be chosen if the port must avoid the young dependency.

Five things that must hold before committing:

- The Rust reader must reproduce, layer for layer, the Guazzo `Document` that `psd.ts` builds today from the same ag-psd object (names, rects, blend, opacity, clipping, effects, adjustment values, text runs).
- The writer must produce files that Photoshop opens with **live, editable text** and live effects — Guazzo's whole export premise ([`psdexport.ts:1-31`](../../src/engine/psdexport.ts#L1-L31)).
- Masks must survive as either real PSD masks or a documented, tested bake; no silent double-application.
- Pass-through groups and clipping must round-trip through `lsct` and the clipping byte, since Guazzo's tree semantics depend on both.
- No panics on malformed input: every length is validated against the remaining buffer (the `psd` crate's #68/#70 are the cautionary tale).

Three riskiest unknowns to prototype first:

1. **`TySh` + Engine Data fidelity** — write one point-text and one box-text document from Rust, open in Photoshop, confirm the text is still editable, correctly positioned and not reflowed; this is the single most fragile structure in the format.
2. **`lmfx` effect descriptors** — round-trip Guazzo's eight effect kinds (and a group effect via `lfxs`) through Photoshop and confirm parameters and stacking order survive.
3. **Mask + clipping + pass-through interaction** — verify that a masked, clipped layer inside a pass-through group composites identically in Photoshop and in Guazzo after a Rust write, including `defaultColor` and disabled masks.
