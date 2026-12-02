
## ADR-086 - Patch tool runs through Rust and joins whole-app recording

Safe `src/engine/patch.ts` gained `patchWithWasm`: for any selection it builds a temporary one-layer Document from the target `TileGrid`, uploads the mask coverage through the new `Engine::set_selection_alpha`, calls `Engine::patch(dx, dy)` (backed by `guazzo_core::patch::patch_from_offset`), reads back the project JSON and copies the full canvas into the original grid with `readRect`/`writeRect`. Errors and a zero offset stay on the original TypeScript path; `src/main.ts` was not edited. Patch pushes one `Patch` history entry.

A five-case parity probe (`cases=5 calls=5 mismatches=0`) compared TypeScript and Rust results for integer, fractional, tiny, out-of-bounds and off-canvas selections. Headless Edge on `index.html?engine=wasm` selected a rectangular marquee, drew a selection, chose the Patch tool and dragged an offset: one `patch` call, `notice:false`, `SMOKE PASSED`.

The new `patch` op is recorded through `engine-scenario.ts`, the gated `scenario-rs` port and both `scripts/engine-cli.mjs` backends. The `patch-tool` scenario (grey canvas, blue source rectangle, rect selection, patch dx=3 dy=2, undo) raises the harness to thirty app cases and thirty-one unit cases. scenario-rs gate 31/31, original/facade replay 30/30, worktree front-door 30/30 at 0.0 % fallback (0/30), lift all checks green on a lifted copy. Browser CI 81 files / 826 tests, workspace 723 tests, clippy clean, conformance 79/79. Goal remains open.

# Guazzo → Rust: decisions

Short ADRs, numbered in order, never renumbered. A changed decision gets a new ADR that
supersedes the old one. Status values: proposed, accepted, superseded by ADR-nnn.

## ADR-001: Shape — native Rust app, engine first

Status: accepted (2026-11-23)

Context: Guazzo is an offline desktop image editor: a 15.4k-line pure engine behind a 19.6k-line
DOM/canvas UI and a Tauri/WebView2 shell. The user chose "engine first behind the current UI, then
native shell", with the original kept runnable throughout.

Decision: build the Rust engine first, in `app/rust/`, and keep the TypeScript app as the reference
implementation and oracle. The native egui shell follows once the engine's public surface is stable.
The TypeScript app is not deleted until the lift.

Consequences: every engine unit is proven against recorded cases before the UI work starts; the TS
app can still be run for visual comparison; the end state has no Node, no WebView2 and no network.

## ADR-002: Scope — full 1.17.4 parity

Status: accepted (2026-11-23)

Context: the user chose full parity over an MVP.

Decision: every documented feature of 1.17.4 is in scope: painting, selections, masks, adjustment
layers, filters, effects, text, smart objects, PSD round-trip, project files, autosave, LUTs, brush
presets, installer.

Consequences: the port is large (est. 20–40k lines of Rust); it is split into waves and checkpoints.
New features are out of scope until parity is reached.

## ADR-003: Targets — Windows, macOS and Linux

Status: accepted (2026-11-23)

Context: the current app ships for Windows only (Tauri/WebView2, winget).

Decision: the native app must build and run on Windows 10/11 x64, macOS (Apple Silicon and Intel)
and Linux x64. Windows is the first gated target; macOS/Linux CI is added when the shell lands.
The existing Windows installer work is not discarded.

Consequences: no Windows-only APIs in the core; file dialogs, fonts, clipboard, drag-and-drop and
window chrome go through cross-platform crates; platform-specific code is isolated and feature-gated.

## ADR-004: Equivalence — semantic parity

Status: accepted (2026-11-23)

Context: the original encodes PNG/JPEG/WebP through the browser's canvas encoders and parses PSD
through the vendored ag-psd. Byte-identical output across different encoders is not achievable, and
the user chose semantic parity.

Decision:
- Recorded engine cases must match exactly, except floats recorded with `--float-tolerance 1e-9`
  where transcendental math differs.
- Decoded pixels of exports must be identical for PNG and project files; JPEG/WebP are compared with
  a small pixel tolerance because decoder IDCTs differ.
- PSD must round-trip semantically (same layers, masks, modes, text data, bounds); byte equality is
  not required.
- UI behavior must match; screenshots are compared structurally, not pixel-for-pixel.

Consequences: encoders may choose different compression; a behavior difference is a bug unless it is
listed in `known-diffs.jsonl` with a reason and the user's approval.

## ADR-005: Compatibility — all current formats

Status: accepted (2026-11-23)

Context: the user chose to keep every current format.

Decision: read and write `.guazzo.json` projects, the v2 binary autosave, PSD (import and export),
TIFF, PNG, JPEG, WebP, GIF, BMP, `.cube` LUTs and brush preset JSON. The on-disk project and autosave
formats keep their existing field names and layout.

Consequences: the Rust IO layer is a compatibility layer first; optimizations that change bytes on
disk need a version bump and a migration.

## ADR-006: Toolchain and workspace layout

Status: accepted (2026-11-23)

Context: rust-anything 3.3.0, cargo 1.99.1, wasm32-unknown-unknown and wasm-bindgen-cli 0.2.130 are
installed. A local sparse crates mirror runs at 127.0.0.1:5189.

Decision: Cargo workspace at `app/rust/` with crates `guazzo-core`, `guazzo-format`, `guazzo-wasm`,
`guazzo-app`, `guazzo-cli`. Rust edition 2021 for the broadest toolchain support. `wasm-bindgen` only
in `guazzo-wasm` and in the transitional wrappers; the core crates stay portable Rust.

Consequences: the core builds for native targets without wasm dependencies; the wasm façade is the
only place that knows JavaScript.

## ADR-007: The engine boundary is a facade, not per-function `enable`

Status: accepted (2026-11-23)

Context: `rust-anything bridge` keeps classes in TypeScript. Verified on this repo:
`src/engine/tile.ts` bridges only `cropRGBA`/`cropRGBAAt` and keeps `TileGrid` in TS;
`src/engine/document.ts` keeps `Document`. Callers read `tile.data` directly
(`app/src/engine/tile.ts:13-17`, `:19-25`), so a Rust-owned `TileGrid` cannot be dropped in behind
the existing API without changing every caller. `enable` rebinds free functions, not classes or
mutable object graphs.

Decision: class-backed units move into `guazzo-core` with native Rust types. The transitional TS UI
talks to the core through a hand-written `guazzo-wasm` handle and a TypeScript facade that mirrors
`Document`, `Layer` and `TileGrid` for the members the UI uses. Free functions that genuinely stand
alone (for example `blend.ts`) may still use `bridge` → `record` → `diff` → `enable` as an early
proof and as leaf crates the core can depend on.

Consequences: `rust-anything map` will show class units as ported by hand and free units as regular
ports; the gate is applied per crate, and the core crate gets ported tests plus recorded pixel
oracles. No per-frame JSON serialization of documents.

## ADR-008: GUI framework — egui/eframe

Status: accepted; evidence in `research/egui.md`

Context: the UI is immediate-mode-friendly: a central canvas plus docked toolbars and panels, custom
painting, dense keyboard shortcuts, no native widgets required. eframe builds on this host.

Decision: use egui/eframe 0.32 unless the research finds a blocker (text editing, IME, HiDPI,
accessibility, macOS/Linux).

Consequences: custom widgets and a custom text editor are ours; the look is drawn, not native.

## ADR-009: PSD — ag-psd-rs

Status: superseded the provisional decision; evidence in `research/psd.md`

Context: import maps ag-psd's object model (`src/engine/psd.ts`), export builds an ag-psd object and
calls its writer (`src/engine/psdexport.ts`). ag-psd is 23k vendored lines.

Decision: vendor `ag-psd-rs` 0.3.0 as the PSD reader/writer inside `guazzo-format`, adapted to
Guazzo's 8-bit RGB model; harden its writer for the layer/effect/text subset Guazzo emits. Use the
ag-psd shipped 166 PSD + 10 PSB corpus as the conformance suite. Prototype the three riskiest areas
first: `TySh` type layers plus Engine Data, `lmfx` layer effects, and mask + clipping + pass-through.
`psd` 0.3.5 is rejected (read-only, ignores masks, no PSB, panics on ZIP channels).

Consequences: PSD byte output will differ from ag-psd; semantic round-trip is the bar (ADR-004).
Budget estimate from the research: 1–2 weeks integration, 3–6 weeks read gaps, 4–8 weeks writer.

## ADR-010: Raster codecs — `image` plus `tiff`

Status: accepted; evidence in `research/codecs.md`

Context: the browser decodes/encodes PNG/JPEG/WebP/GIF/BMP/TIFF today; the engine has its own TIFF
reader (`src/engine/tiff.ts`).

Decision: `image 0.25.10` with `default-features=false` plus png/jpeg/gif/bmp/tiff/webp
(png 0.18.1, zune-jpeg 0.5.15, image-webp 0.2.4, gif 0.14.2, tiff 0.11.3); no AVIF. Use the
WebView2 canvas as the oracle and a fixture corpus. Exact bytes are required for PNG, lossless
WebP, BMP, GIF and 8-bit TIFF; JPEG must be ≥99.9 % of bytes within ±1. Keep the existing own TIFF
reader semantics for import until the codec tests prove `tiff` matches (including rejecting CMYK
and YCbCr instead of decoding them as RGBA).

Consequences: JPEG/lossy WebP output cannot be byte-identical to Chrome without libwebp; lossy WebP
export may need a dedicated encoder. ICC is bytes-only in `image`; Chrome colour-manages, so wide
gamut images are a known gap.

## ADR-011: Core modules are hand-ported against the mirrored suite

Status: accepted; replaces "every unit gets a rust-anything gate" for the core.

Context: `rust-anything bridge` cannot move class-backed units (`TileGrid`, `Document`,
`SelectionMask`, `History`) because callers mutate `tile.data` through the class. Bridging free
functions out of those modules produces JSON-shaped adapters that do not match the engine's native
API, so a unit-by-unit wasm bridge would add transport code without proving the object graph.

Decision: port the core by hand into `guazzo-core`, mirroring each `src/engine/tests/*.test.ts`
case in Rust and keeping the TypeScript suite as the executable specification. `blend` remains the
recorded proof unit (3326/3326). Before the whole-app lift, generate a whole-app recording and a
facade replay (ADR-007) so the hand ports are checked end-to-end, not only by mirrored tests.

Consequences: the current 349 core tests (401 including `guazzo-format` and `guazzo-app`) prove the
algorithms and their edge cases but do not yet prove bit-for-bit equivalence against the JS engine. No unit is marked `done` in MAP.md without its
mirrored tests; "gate" in MAP means mirrored tests plus clippy, and the recorded gate is still owed.


## ADR-012: Native shell starts with egui basic editing

Status: accepted; wave 4 in progress

Context: the research pinned egui/eframe 0.32.3 as workable on this host, with known gaps in native
menus, rich text and canvas textures above 8k.

Decision: build `guazzo-app` as an eframe binary in this order: canvas + fit transform, brush/eraser/
fill + undo, layers panel, file import/export (project, PNG, PSD). Add text, adjustments, filters,
selection tools and tabs incrementally. The TypeScript app remains the oracle.

Consequences: the current shell is a real editor, not a mock, but it is far from UI parity. Rich text
and IME need the custom editor from `research/text.md` before wave 5.

## ADR-013: PSD is a basic mapping first

Status: accepted; narrows ADR-009 for the first milestone

Context: ag-psd 0.3.0 compiles and exposes the layer model, but the full Guazzo PSD surface
(text Engine Data, effects descriptors, vector fills, adjustment descriptors, smart objects) is
large and needs its own conformance work.

Decision: implement PSD read/write for the raster core now — pixel layers, groups, opacity,
visibility, blend modes and raster masks — and report text/adjustment/effect/vector recipes as
avoided features instead of silently dropping them. Bake masks into alpha on import; export masks
as full-canvas `LayerMaskData`. Keep `guard_budget` at 2000 nodes / 768 MiB. Defer the full
descriptor round-trip to wave 5 with the ag-psd corpus.

Consequences: files with live type/effects do not round-trip yet; the app tells the user how many
features were avoided. The PSD path is usable for raster artwork and is covered by round-trip tests.


## ADR-014: Single-document native shell first; tabs deferred

Status: accepted; wave 4

Context: the native shell holds one document plus history, selection, file path and autosave state in
`GuazzoApp`. Tabs are present in Guazzo 1.17.4 and the autosave format already carries up to 32 tabs.

Decision: ship the single-document shell for this milestone and keep the autosave tab list at one
entry. Tabs require moving document-scoped state into a `Tab` struct and are deferred until the
single-document editing surface is at parity. The app still reads and writes multi-tab autosave
snapshots through the format layer.

Consequences: the UI is not yet tabbed; `AutosaveSnapshotInput` supports tabs and can be expanded
without changing the on-disk format.


## ADR-015: Tabbed shell landed

Status: accepted; supersedes ADR-014's deferral

Context: Guazzo 1.17.4 is tabbed and its autosave v2 already stores up to 32 tabs. ADR-014 shipped a
single-document shell first and kept the autosave list at one entry.

Decision: tabs now live in `GuazzoApp.tabs: Vec<Option<TabState>>`. The active tab's slot is `None`;
inactive slots own `Document`, active layer, `History`, file path, name, selection, stroke snapshot,
text draft, zoom and pan. `capture_tab`/`apply_tab` move that state; `add_tab`, `switch_tab`,
`close_tab` maintain the invariant. Autosave encodes every slot and restore rebuilds them.

Consequences: each tab keeps its own undo stack, selection and view. History is not persisted across
restarts (same as before). Closing the last tab resets to a blank 1024×768 document.

## ADR-016 — WASM engine is opt-in; Export As, Flatten, Merge Down, Duplicate/Add/Delete Layer, layer flags/blend, group authoring, raise/lower, Image rotate/flip/resize and Trim are Rust-backed

`guazzo-wasm` builds two wasm-bindgen targets from one `Engine` handle: `pkg/`
(Node smoke test) and `pkg-web/` (browser). `src/engine/wasm.ts` is the only
module that imports the generated binding; every failure throws to a caller that
falls back to the TypeScript path.

Browser commands now use Rust when the engine is switched on:

- **Export As…** (PNG/JPEG/WebP) serializes the document, composites through
  Rust, draws the result through a canvas, and encodes. PSD export stays on the
  TypeScript writer.
- **Layer → Flatten Image** serializes the document, calls `Engine::flatten`,
  deserializes the returned project, and installs it through `setDocInTab` so
  the browser history gets one undoable entry. This is the first *editing*
  command routed through Rust.

Selection is explicit and defaults to the original engine:

- `?engine=wasm` or `localStorage.setItem("guazzo-engine", "wasm")` opts in;
- anything else, a missing `pkg-web/`, a `file://` single-file build, or any
  error falls back to the TypeScript path with a visible notice.

`guazzo-wasm/conformance.mjs` records 79 cross-engine cases: it builds documents
with the TypeScript engine, serializes them exactly as the browser saves,
composites through Rust, and requires every byte to match. `test-engine.cjs`
also exercises `Engine::flatten` (two layers → one, composite preserved). A
real headless-Edge run with `?engine=wasm` verified Flatten Image showed
“Flattened with the Rust engine”, one layer, one undo entry, and undo restored
the layers. Repeating the run with the browser module blocked showed the
fallback notice and the same one-layer flatten through TypeScript. Merge Down has the same split: the Rust engine performs the pixel composite, a direct browser-adapter call produced a one-layer document with the merged pixel, and a refusal such as merging a blank layer is surfaced from Rust without touching the document. The project JSON does not serialize the active layer, so the adapter takes its id and restores it with `set_active_layer` before merging; the node smoke test and a real-browser adapter call both merge a middle layer, not the top one, leaving `Background` + `Top` over the lower layer, while an unknown id refuses with `Merge Down: the active layer is not in this project`.

This is still a narrow bridge: the canvas, tools, PSD writer and most commands
use TypeScript. Export As was restored after the browser branch dropped the
earlier wiring and was re-proven through the real dialog: choosing PNG and
pressing OK produced “Exported with the Rust engine”. The Image menu's Rotate
90 CW/CCW/180 and Flip Horizontal/Vertical now also go through `Engine::rotate`
/ `Engine::flip` when the switch is on: the real menu produced “Rotate 90 CW
with the Rust engine”, swapped the canvas to 768×1024 and added one undo entry,
and a direct adapter call verified rotate 90/180 dimensions and horizontal flip
on a serialized project. Image Size and Canvas Size now use `Engine::resize` /
`Engine::resize_canvas`; the real menus produced “Image Size with the Rust
engine” (512×384) and “Canvas Size with the Rust engine” (600×500), each with
one undo entry. Add Layer runs through `Engine::add_layer_above`, which inserts
the new layer directly above the active layer (inside its group when nested);
the browser command was proven in headless Edge with status “Layer added with
the Rust engine” and History 1/1. Delete Layer calls
`Engine::delete_layer`, which refuses the last layer and selects the next/previous
sibling or parent; headless Edge deleted the newly added layer with status
“Deleted with the Rust engine” and History 2/2. Layer visibility and lock
use `Engine::set_layer_visible` / `set_layer_locked`; the headless-Edge run
showed History `Hide Layer` and `Lock Layer`, the eye/lock buttons flipped,
and status `Lock Layer 1`. Duplicate Layer runs through `Engine::duplicate_layer`; the
Layer menu produced “Duplicated with the Rust engine”, inserted “Layer 1 copy”
above its source, and Ctrl+Z restored the two-layer document. New Group,
Group Layers and Ungroup use `Engine::new_group_above`, `group_layer` and
`ungroup`; in headless Edge, Group Layers wrapped the active layer into
`Group 1` (History 1/1), then Ungroup released it back to `Layer 1` +
`Background` (History 2/2). Raise/lower uses `Engine::move_layer_relative`;
the Layers panel produced “Layer moved with the Rust engine”, reordered the
active layer among its siblings, and added one history entry (no entry when the
layer is already at the edge). Layer blend modes use `Engine::set_layer_blend`;
the Layers panel's blend selector goes through the injected `setBlendMode`
dependency, so `main.ts` can route the edit through `rustGroupEdit` instead of
mutating the layer and pushing history directly. In headless Edge the selector
produced “Blend Normal → Multiply Layer 1” (History 1/1), then “Blend Multiply →
Screen Layer 1” (History 2/2); Ctrl+Z restored `multiply`, proving the Rust
document history, and the wasm resources loaded with no fallback logs. Trim uses
`imageops::trim_document`, `Engine::trim` and the browser `trimDoc` path:
composite, `trim_bounds`, then `crop_document`; `None` means the document is
already tight and the browser reports “Nothing to trim” without adding history.
In headless Edge a stroke on a 1024×768 canvas trimmed to 98×61 with “Trim with
the Rust engine” (History 2/2), and Ctrl+Z restored the full canvas (1/2).
A full `GUAZZO_ENGINE` switch for every edit path remains open.

## ADR-017 — Session selection lives on Document so it shares the undo stack

Status: accepted

Context: the native shell kept selection in `GuazzoApp` while undo/redo only
traversed `History` entries that mutate `Document`. Selection changes therefore
never appeared in History and could not be undone, unlike the TypeScript app's
`pushHist(selectionCommand(...))`.

Decision: add `Document::selection: Option<SelectionMask>` as session state that
is **not** serialized into project files or autosave. Selection commands push a
`HistoryEntry` whose undo/redo closures swap that field. Pixel edits leave it
untouched, so both kinds of action interleave in one stack.

Consequences: every `Document::new` starts with no selection; project load,
autosave restore, resize/rotate/perspective document replacements start from no
selection unless the caller sets one; `composite` and project serialization
ignore the field. Undo now restores both pixels and selection in the order they
changed, and History shows labels such as `Select All`, `Deselect`, `Marquee
select`, `Lasso select`, `Polygon select`, `Quick Selection` and `Pen select`.


## ADR-018 — Basic live text crosses the PSD boundary as TySh

Status: accepted; narrows ADR-013's first milestone

Context: the first PSD mapping rasterised text on export and warned on import, so
a text layer lost its live recipe even though `ag-psd` models `TySh` and
EngineData.

Decision: map Guazzo's text recipe to a single-block `LayerTextData` with base
style, per-line style runs, justification and a point/box shape flag. Export
writes the raster pixels plus `additional_info.text`; import reads that record
back into `layer.text_data`. Multi-run/per-character semantics beyond the
recipe's line blocks, warps and path text remain out of scope.

Consequences: text layers round-trip through PSD with editable font, size,
colour, align, bold/italic/underline/strike and line breaks. Colour quantises
through the engine-data float path (±1 channel). Vector recipes still rasterise or
warn; supported layer effects cross as `lmfx` (ADR-019), and 15 adjustment kinds
cross as native PSD adjustment records (ADR-020).


## ADR-019 — Supported layer effects cross PSD as `lmfx`

Status: accepted; narrows ADR-013's effect milestone

Context: the first PSD mapping rasterised effects and warned on import, even though
`ag-psd` exposes the `lmfx` descriptor collections. A styled layer should stay
editable after a PSD round-trip.

Decision: map Guazzo's drop/inner shadow, outer/inner glow, stroke, solid fill,
gradient overlay and bevel to `LayerEffectsInfo` on export, and read them back on
import for both groups and pixel layers. Colours are RGB, sizes are pixel
`UnitsValue`s, opacity stays 0..1, stroke is outside/colour, bevel is inner with
up/down direction, and gradients use a solid two-stop descriptor. Satin and
pattern overlay remain unsupported and are omitted.

Consequences: supported effects round-trip with their numeric parameters and
colours; a PSD authored elsewhere with unsupported effect kinds loses only those
kinds on import. PSD byte output still differs from ag-psd; semantic parity is
the bar (ADR-004). The workspace is now 413 tests (format 15).


## ADR-020 — Adjustment layers cross PSD as native adjustment records

Status: accepted; narrows ADR-013's adjustment milestone

Context: adjustment layers were rasterised or dropped on export, so a PSD
round-trip lost every live recipe. `ag-psd` already models the native
`adjustment` records for brightness/contrast, levels, curves, exposure,
vibrance, hue/saturation, colour balance, black & white, photo filter, invert,
posterize, threshold, gradient map, channel mixer and selective colour.

Decision: export each supported `layer.adjust` spec into the matching
`AdjustmentLayer` variant and import it back into the native JSON spec. Values
map directly (brightness, contrast, levels, curves, exposure stops/offset/gamma,
hue/sat/lightness, colour-balance triples, black-white bands, photo-filter
density, posterize levels, threshold level, gradient stops, channel-mixer
percentages, selective CMYK); colours are RGB and PSD quantisation is accepted
at ±1 channel. Levels channels equal to the identity are omitted on import so
the composite levels still apply; empty curve channels are ignored; hue/sat
band overrides map the six `HueSaturationAdjustmentChannel` records.
Colour Lookup crosses as a `clrL` 3D LUT (`cube` text, ≤16 MiB on import).
Desaturate has no Photoshop adjustment record; when any adjustment layer has no
live record, `document_to_psd` writes a single flattened image (the original
exporter’s fallback) so appearance survives instead of an empty layer.
Hue/sat colourise remains unsupported; hue/sat band overrides cross through the
six PSD channels. Adjustment-layer masks cross as real PSD mask records, with
Guazzo's inverse coverage converted to PSD white=reveal on export and back on
import.

Consequences: supported adjustment layers stay editable through a PSD
round-trip and compare equal within one channel on a five-probe-pixel semantic
test. Photoshop-authored records outside the mapped subset import
approximately or are dropped; PSD byte output still differs from ag-psd.
Workspace 413 tests (format 15).

## ADR-021 — Solid fills cross PSD as `SoCo`; gradient/pattern fills flatten

Status: accepted; narrows ADR-013's fill milestone; gradient half superseded by ADR-036 (live `GdFl` export)

Context: Guazzo fill layers can be solid, linear/radial gradient, or pattern.
`ag-psd` 0.3.0 models a solid colour content record (`VectorContent::Color`),
but its gradient vector writer is a stub that returns a strict violation and is
skipped by the writer; it has no Guazzo-compatible pattern record either.

Decision: export solid, unmasked fill layers as `VectorContent::Color`
(`SoCo`) and import both solid colours and ag-psd `SolidGradient` records into
live Guazzo fill specs. Any fill layer that cannot be written live — gradient,
pattern, or masked — triggers the same whole-document `Flattened` image
fallback used for unsupported adjustment layers, preserving appearance.

Consequences: solid fills stay editable across a PSD round-trip; gradient fills
authored by Guazzo survive as pixels, and gradients authored elsewhere import
live but re-export as pixels. PSD byte output still differs from ag-psd;
semantic parity is the bar (ADR-004). Workspace 413 tests (format 15).

## ADR-022 — Layer masks cross PSD with white=reveal polarity

Status: accepted

Context: Guazzo layer masks store inverse coverage in the red channel (255 hides),
while PSD user masks use luminance as coverage (white reveals). The exporter's
first mask pass wrote the stored value directly, inverting the mask in Photoshop.

Decision: export layer masks as full-document `LayerMaskData` with
`red = 255 - stored`; import pixel-layer masks by baking the PSD luminance into
alpha as before, and import adjustment-layer masks as live Guazzo masks
(`stored = 255 - red`) so their recipes stay editable. Unreadable adjustment
masks warn instead of silently dropping. Mask records use pixel-unit bounds and
`default_color = 0`.

Consequences: exported masks have the correct polarity and adjustment masks
survive a PSD round-trip; pixel masks remain baked into alpha on import,
matching earlier behaviour. PSD byte output differs from ag-psd; semantic
parity is the bar. Workspace 413 tests (format 15).

## ADR-023 — Select ▸ Modify reuses the core morphology operations

Status: accepted

Context: the native shell exposed Select All/Deselect/Inverse but not the
original Expand/Contract/Feather/Smooth/Border commands, even though
`guazzo-core::selectops` already ports them and mirrors the TypeScript tests.

Decision: add a Select menu and a small amount dialog that applies
`expand_selection`, `contract_selection`, `feather_selection`,
`smooth_selection` or `border_selection` to the current selection, then pushes a
single selection `HistoryEntry` labelled with the command. The dialog clamps the
amount to 1..=200 px; no selection means a status hint instead of an implicit
Select All.

Consequences: selection morphology is now undoable in the native app and shares
the selection/document history stack. Grow/Similar/Colour Range/Refine later joined
the same dialog. Workspace 421 tests (app 54).

## ADR-024 — Tab overview uses cached modal thumbnails

Status: accepted

Context: the native shell had a tab bar but no spatial overview of open documents;
Guazzo 1.17.4 has tabs, and switching by eight-character labels is slow once a
session has several documents. The request was explicitly Rust-only, with no
TypeScript changes.

Decision: add a modal `Tab Overview` grid opened by Ctrl+Tab, an `Overview` tab-bar
button, or View → Tab Overview. Each card shows the tab name, an active border and
a 320×200 RGBA thumbnail produced by `thumbnail_rgba` (per-destination box average,
never upscaled) from `Document::composite`. Thumbnails are cached in
`overview_cards`; `overview_dirty` forces a rebuild when the modal opens or the tab
set changes. Clicking a thumbnail switches tabs; `×` closes a tab; Esc/backdrop/Close
dismiss the modal. All editing shortcuts are gated while the modal is open.

Consequences: the overview is self-contained in `guazzo-app` and observes each tab's
own document size. Thumbnail composition runs synchronously on the UI thread when the
modal opens, so opening it costs one composite per tab (large documents or many tabs
can stall briefly); moving generation to a background task is future work. The audit
also fixed `apply_tab` clearing sampler/count/ruler/note session state after restoring
it. Workspace 421 tests (app 54).

## ADR-025 — Quick Mask paints the selection, not a layer

Status: accepted

Context: the original Quick Mask mode edits `SelectionMask` directly, with hard
0/255 dabs keyed from brush luminance (dark protects, light selects), a rubylith
overlay on selection alpha below 128, and an undo entry that restores the
selection rather than layer pixels. The native shell already has session
selection on `Document` and a shared selection/document history.

Decision: implement Quick Mask in `guazzo-app` without new core code. Toggling
(Q, Select menu, or toolbar) disables mask editing/overlay, creates a full-canvas
selection when none exists, and forces the brush. Painting loops the brush disc
and writes 0 or 255 into the selection; opacity, hardness and the active tool do
not alter the target. Each stroke captures the prior selection once and commits
one `HistoryEntry` labelled “Quick Mask”. The composite view bakes a straight-
alpha rubylith (RGB 214/46/62, alpha 140) wherever selection coverage is below
128, so no extra texture is cached.

Consequences: Quick Mask shares the single undo stack with pixel edits and is
session-only (selection is not serialized). It is disabled on tab switch,
document replacement and blank documents. Tests cover protect/select/undo and
the two app-side branches; visual verification confirmed the overlay, marching
ants and “Quick Mask” history entry.

## ADR-026 — Text font picker enumerates installed families

Status: accepted

Context: the original text tool lists available font families and loads font
files; the native editor previously exposed a free-text family field, so users
had to know a family name and could not discover installed fonts. The rasterizer
already resolves `Family::Name` through cosmic-text's platform font database.

Decision: add `text_tool::font_families()` backed by a process-wide `OnceLock`.
It constructs one `FontSystem`, reads `db_mut().faces()`, collects every non-empty
family into a sorted `BTreeSet`, and returns the list. The Text dialog replaces
the text field with a searchable-style `ComboBox` over that list; the recipe
still stores a plain family string, so existing documents and PSD text records
are unchanged.

Consequences: font discovery costs one platform font scan per process (cached),
not per frame. File loading is added by ADR-027; per-character rich runs remain
future work. A test asserts the list is non-empty and sorted; visual
verification confirmed the dropdown lists installed families such as Arial,
Bahnschrift, Baskerville and Berlin Sans FB. Workspace 421 tests (app 54).

## ADR-027 — Session-only TTF/OTF font loading

Status: accepted

Context: 1.17.4's text options expose “Load font…”, accepting a `.ttf/.otf/.woff/
.woff2` file, registering it as a browser `FontFace` and selecting its family.
The native rasterizer needs the bytes registered into each `FontSystem` it
constructs. Fonts are session-only in the original; recipes store only a family
name, so a document opened later on a machine without that family falls back to
the platform's substitution.

Decision: `text_tool::load_font(Vec<u8>)` parses the file through fontdb 0.23,
reads the first non-empty family from the face metadata, and stores the bytes in
a process-wide `Mutex<Vec<LoadedFont>>` (64 MB cap, duplicate family replaces its
bytes). `rasterize_text` loads every registered face into the fresh `FontSystem`
before shaping. `Text` dialog's `Load font…` uses `rfd` filtered to
`.ttf`/`.otf`, then selects the reported family by name. Fonts are not loaded
from projects or autosave.

Consequences: loading is native-format at introduction — WOFF/WOFF2 required a
decompressor and were not accepted (superseded by ADR-029); malformed files report “font file is not a
readable TTF/OTF font” and leave the current family selected. Loading a very
large face adds its parse cost to each subsequent text rasterization, acceptable
for occasional Apply. Tests cover junk data, empty data, a real Arial file when
present, registry lookup and rasterization through the loaded family.


## ADR-028 — Filter gallery mirrors the 1.17.4 filter table

Status: accepted

Context: 1.17.4 exposes 30 filters from a `FILTERS` table (id, group, label,
range, default, value formatter). The native shell previously offered only five
hard-coded filters (blur/sharpen/unsharp/noise/pixelate), so most engine filter
code was unreachable.

Decision: copy the original table into `FILTER_SPECS` (`FilterSpec { op, group,
label, min, max, default }`) and dispatch each `FilterOp` to the already-ported
`guazzo_core::filter` / `guazzo_core::filters2` function with the same companion
parameters as the TypeScript `run` closures. The Filter menu is generated from
the table grouped by `group`; choosing an entry opens a dialog seeded with the
original default, and Apply runs against the active pixel layer, clipped to the
selection bbox and mask. History labels include the value suffix (`Gaussian
Blur σ4`, `Gaussian Blur σ4 (selection)`) and the operation is undoable.

Consequences: all 30 filters are reachable without new core code. Filter
operations remain synchronous on the UI thread (same as the original); large
canvases can block briefly. The dialog is modal per-filter, not a live preview —
the original also applies on OK. Tests assert the table is complete/well-formed
and that Solarize respects a selection mask. Workspace 423 tests (app 56).

## ADR-029 — WOFF/WOFF2 font loading via wuff

Status: accepted

Context: 1.17.4 accepts `.woff`/`.woff2` in its Load font dialog; the native
loader initially rejected them because fontdb/ttf-parser decode only raw SFNT.
`wuff` 0.2.10 is a pure-Rust WOFF1 (zlib) and WOFF2 (brotli) decoder with a
native MSRV, so no C toolchain is added.

Decision: `text_tool::load_font` sniffs the `wOFF`/`wOF2` signatures, decodes to
SFNT bytes with `wuff::decompress_woff1` / `decompress_woff2`, enforces the same
64 MB cap on the decoded output, then registers the bytes as before. The file
dialog filter is `ttf/otf/woff/woff2`. Decoder failures return
“font file is not a readable WOFF/WOFF2 font”. Tests synthesize a WOFF1 wrapper
around the installed Arial TTF (zlib-compressing each table) and load it through
the same path; malformed `wOFF`/`wOF2` inputs are rejected.

Consequences: WOFF/WOFF2 become session-loadable with no external tooling.
WOFF2 coverage depends on wuff’s brotli decoder; malformed or DRM-wrapped fonts
fail cleanly. The suite ships a small Apache-2.0 Roboto WOFF2 fixture under
`guazzo-app/tests/data/`, so both WOFF1 (synthetic wrapper over the installed
Arial TTF) and WOFF2 (real brotli-compressed container) are exercised end to end.
Workspace 426 tests (app 59).

## ADR-030 — Group authoring in the native shell

Status: accepted

Context: the original Layer menu offers New Group, Group Layers and Ungroup
(the same trio is on layer-row context menus), and groups are real document
nodes with pass-through, masks, clipping and effects. The native shell imported
groups from projects/PSD and rendered them in the flat `all_layers()` order, but
had no way to author one and its panel listed group children before the group.

Decision: author groups as whole-document snapshots through
`replace_document_with_history`, exactly like resize/flatten/text edits. This
keeps one undo entry per tree edit and needs no new core command; the cost is a
full document clone at each authoring action, acceptable for an explicit menu
command. `new_group` inserts above the selected sibling, `group_selected_layer`
wraps the active node at its own index, and `ungroup_selected_layer` releases
children at the group's index. The layer panel now walks the tree top-down
(group header, then children, 12 px per depth) instead of reversing a flat DFS
list, which also fixes the previous child-before-group order. Tests cover
nesting/undo, empty-group plus ungroup/undo restore, and row ordering.

Consequences: group tree edits are undoable but memory-heavy (one full document
copy); history does not record which node was active, so undo/redo may leave a
different selection. Drag-to-reparent and row context menus remain future work.
Workspace 428 tests (app 61).

Amendment (round 26): layer authoring now also covers the row context menu and
tree moves. Raise/Lower, Delete, Move Into a group, and Move Out of a group each
clone the document before mutating and push one whole-document `HistoryEntry`
(`push_document_snapshot`), so reordering and deletion are undoable. `Move Into`
filters out the moving node and its descendants; moving is a menu action rather
than drag-and-drop. The context menu mirrors the Layer menu (duplicate, delete,
raise, lower, new group, group layers, ungroup). Workspace 430 tests (app 63).

Amendment (round 27): layer rows are now drag sources. Dragging a row and
releasing it over a group appends the layer to that group; releasing it over
another row inserts it directly above that row, preserving the dragged layer's
subtree. The drop uses `Document::remove_layer_from` + `insert_layer` (not
`move_layer_to`) so the target index is computed from the row being dropped on,
with a same-parent index shift for forward moves. Every successful drop pushes
one whole-document `HistoryEntry` (`Move Into {group}` or `Reorder Layer`), and
groups cannot be dropped into themselves or a descendant. Workspace 431 tests
(app 64).

## ADR-031 — Undoable layer properties

Context: the original pushes history for visibility, lock, blend mode and
opacity changes (`propertyCommand`). The native shell previously mutated these
fields without history, so the Layers panel could not undo them.

Decision: add `set_layer_visible`, `set_layer_locked`, `set_layer_blend` and a
pending-property snapshot for the opacity slider. Visibility/lock/blend capture
one whole-document snapshot and push a `HistoryEntry` immediately; opacity
captures the snapshot on the first changed frame and commits on drag end (or on
a non-drag change), so dragging the slider produces one history entry rather
than one per frame. Labels mirror the original (`Show/Hide`, `Lock/Unlock`,
`Blend {old} → {new}`, `Layer Opacity N%`).

Consequences: property edits are undoable with the same whole-document cost as
group/move operations. The lock checkbox is the first lock UI; existing paint
and tool guards already honour `Layer::locked`. Workspace 432 tests (app 65).

## ADR-032 — Native smart objects and rasterize commands

Context: the original stores an immutable source in `Layer.smart`, re-renders
it for placement, and offers Convert to Smart Object, Rasterize Smart Object,
Replace Contents and Rasterize Type. The native shell had the smart core
(`smart_source_from_grid`, `render_smart_into_grid`, `content_bounds`) and a
project-file representation, but no commands.

Decision: add four whole-document-snapshot commands. Convert captures the
current pixel grid as the immutable source and labels the layer smart;
Rasterize Smart Object drops the source while keeping the rendered pixels;
Replace Contents decodes a user-selected PNG/JPEG/GIF/BMP/WebP/TIFF, then
re-renders the new source into the smart object's tight content bbox; Rasterize
Type drops the live text recipe and keeps the raster. Menu items are enabled
only when their precondition holds, and the same commands appear in the layer
row context menu.

Consequences: smart-object edits are undoable at document granularity, match
the original's source-vs-render split, and do not add new core code. PSD
smart-object PSD round-trip later closed by ADR-035; vector smart objects remain a wave-5 gap. Workspace
434 tests (core 349, app 67, format 15, blend 3).

## ADR-033 — Live preview while editing an adjustment layer

Context: adjustment layers render from their recipe, so changing a slider
should update the canvas immediately, as in the original. The native dialog
previously only wrote the recipe on Apply.

Decision: capture a whole-document baseline on the first preview change while
the Adjust window is open on an `Adjust` layer, then rewrite `layer.adjust`
from the dialog each frame. Apply turns the baseline into one undo entry;
closing the window (or the X) restores the baseline. Pixel-layer adjustments
still commit only on Apply. `adjust_preview_before` resets on tab/document
switches so it cannot restore a stale document.

Consequences: adjustment-layer editing previews live and cancels cleanly
without per-frame history. The preview path mutates the live document, so a
crash before Apply leaves the previewed recipe in the autosave snapshot; this
matches ordinary unsaved edit behaviour. Workspace 435 tests (app 68).

## ADR-034 — Platform data directories for autosave

Context: autosave was written under `%LOCALAPPDATA%\Guazzo` on every platform.
On macOS and Linux `LOCALAPPDATA` is normally unset, so the app silently fell
back to the system temp directory and lost snapshots on reboot.

Decision: resolve the data root per target: `LOCALAPPDATA` on Windows,
`~/Library/Application Support` on macOS, and `$XDG_DATA_HOME` (absolute only)
or `~/.local/share` on other Unix systems, appending the app folder. Keep
`GUAZZO_AUTOSAVE_DIR` as the explicit override, and factor path assembly into
`autosave_path_from` so it is testable without mutating process environment.

Consequences: autosave lands in the conventional per-user location on all
three targets. Installers, bundles and signing are still absent; this only
fixes the runtime path contract. Workspace 436 tests (app 69).

## ADR-035 — PSD embedded smart-object sources cross as raw linked-file blocks

Context: `ag-psd 0.3.0` exposes `Psd::linked_files` but neither reads nor writes
the linked-file tagged blocks (`lnk2`/`lnkD`/`lnk3`/`lnkE`); the field is empty
after `read_psd`, so a placed layer's `SoLd` id cannot be resolved through the
public API. `write_psd` likewise has no `lnk2` writer, so a self-generated PSD
cannot exercise the import path.

Decision: scan the PSD bytes for `8BIM`/`8B64` tagged blocks with those keys,
parse the `liFD` linked-file records (Pascal GUID, Unicode name, type/creator,
u64 payload length, optional descriptor, payload), and build an id-to-bytes map
before `walk_import`. A placed layer whose id resolves gets a `SmartSource`
decoded through the raster codec path; missing or undecodable payloads warn and
leave the layer as ordinary pixels.

For export, every `Layer.smart` becomes a placed layer with a deterministic GUID
plus an embedded PNG linked-file record. After `ag_psd::write_psd`, append one
`8BIMlnk2` block at the end of the layer-and-mask section and grow that section's
length in place. This keeps the block inside the PSD section Photoshop parses
while leaving all inner section lengths untouched.

Consequences: real Photoshop smart objects import at full quality, and Guazzo
smart objects now round-trip through PSD (render proxy + embedded source).
The scan is defensive (bad records are skipped), supports all four tag aliases,
and is covered by two tests: an injected-block import and a document round-trip.
Remaining PSD gap is vector-shape+live text-run fidelity. Workspace 438 tests
(format 17).

## ADR-036 — Linear/radial gradient fills cross PSD as live `GdFl` records

Context: `ag-psd 0.3.0` parses and writes `SoCo` colour vector fills but its
vector-content serializer rejects gradients (`vector_keys: gradient vector
content serialization not yet supported`). Guazzo therefore flattened gradient
fill layers to a single composite image, losing the live fill on round-trip.

Decision: vendor the MIT-licensed `ag-psd 0.3.0` crate under
`app/rust/guazzo-format/vendor/ag-psd` and patch `vector_keys.rs` with a focused port of the
upstream `parseGradient`/`serializeGradient` plus `SolidGradient` handling in
`parse_vector_content`/`serialize_vector_content`. The workspace redirects the
dependency with `[patch.crates-io]`. The patch supports colour stops, locations,
midpoints, opacity stops, smoothness, style (linear/radial/angle/reflected/
diamond), angle, scale, reverse and dither. Guazzo only emits linear/radial with
100 % scale and opaque stops; pattern and noise gradients remain unsupported.

`fill_to_psd` now emits `VectorContent::SolidGradient` for a fill with a
gradient (two stops minimum), with Photoshop's counter-clockwise angle
(`360 - Guazzo angle`) and no explicit `Scl`, and `fill_from_psd` already
rebuilds a live `FillGradientSpec`. Pattern fills and masked fill layers still
fall back to one flattened image.

Consequences: linear and radial gradient fills round-trip as live vector-fill
records and are readable by the original TypeScript ag-psd 34.2.1 (verified by
writing with Rust and reading the same bytes with the JS library: type `solid`,
style `linear`, angle `315`, stops intact, no scale field). The original
TypeScript `psdToDocument` also imports a Rust-written gradient PSD as a live
`fill` layer with `gradient:{type:"linear",angle:45,stops:[…]}`. The workspace gained
a vendored dependency to maintain; the patch is covered by the fill round-trip
test (linear angle 45, radial, byte/composite assertions). Workspace 438 tests
(format 17). Not yet opened in Photoshop itself.

## ADR-037 — Vendored `ag-psd` patch policy

Context: ADR-036 vendors a third-party crate to add gradient vector-fill
support that the published release lacks.

Decision: keep the vendored copy source-identical to `ag-psd 0.3.0` except for
the focused additions in `src/additional_info/` (gradient fills, ADR-036, and
the `vmsk` alias fix, ADR-057); do not accept unrelated edits there. Any further format work that needs upstream changes
should extend the same focused patch and record the reason in an ADR, rather
than forking more files. The crate's MIT license file stays in
`app/rust/guazzo-format/vendor/ag-psd/LICENSE`.

Consequences: upgrades require re-applying or upstreaming the patch. The patch
is small enough to review and is exercised by the format tests.

## ADR-038 — Preserve imported text runs when a recipe is unchanged

Context: editing a text layer rebuilt its recipe as one uniform segment per
line, silently discarding per-run bold/italic/font/underline/strike styling
that came from a PSD, project file, or earlier run-aware editing. A separate
bug split new text on the literal two-character sequence `\n` instead of
newlines, collapsing multi-line recipes into one line.

Decision: `TextDraft` retains `original_lines` (the recipe's `lines` array) and
`original_content` when an existing layer is opened for editing. If the plot
text is unchanged and the current base style still matches the layer's stored
base style, `apply_text` returns without touching pixels, the recipe, or
history (`Text layer unchanged`); this keeps imported per-run styling and its
rendered pixels intact. Otherwise it writes uniform segments split on real
newlines. New text never has an original recipe. The whole-document edit entry
remains unchanged for actual edits.

Consequences: applying an untouched imported text layer is a true no-op and no
longer flattens runs or re-stamps pixels. Changing the text or one of the
full-layer style controls still normalises the recipe, and per-character run
editing remains future work. Workspace 440 tests (app 71, core 349, format 17,
blend 3).

## ADR-039 — Native packaging is scripted per OS

Context: the native binary needs an icon, Windows file version metadata, no
console window in release, and a reproducible portable package. The original
Tauri installer cannot package the egui binary.

Decision: the release build uses `windows_subsystem = "windows"`; a Windows
build script embeds `src-tauri/icons/icon.ico` and version strings from
`guazzo-app/Cargo.toml` through `winres`, with GNU ld forced to keep the
resource archive via `--whole-archive`. `package-windows.ps1` builds and zips
`Guazzo-<version>-windows-x64/` with the exe, README, LICENSE, NOTICE and
third-party notices. `package-macos.sh` and `package-linux.sh` produce an
unsigned `.app` and a portable Linux tarball; they are syntax-checked only and
must run on their target OS. `check-platforms.sh` type-checks `guazzo-app` for
`x86_64-unknown-linux-gnu` and `x86_64-apple-darwin` from the Windows host; the
Windows resource embed now skips non-Windows targets so the cross-check is
warning-free.

Consequences: the Windows portable ZIP is built, metadata-checked and
launched in this environment. Both non-host targets now type-check; runtime
bundling remains unverified, and
signed/notarized installers plus winget are still future work. The native
crate version tracks the app version (currently 1.18.3).

## ADR-040 — PSD text runs keep size and colour overrides

Context: Guazzo's text recipe allows each segment to override font, size and
colour. The PSD bridge already carried per-run font, bold, italic, underline
and strike through `style_runs`, but import ignored size and fill colour and
export always used the layer's base size and colour.

Decision: `text_run_style` reads optional `size` and `color` fields from each
recipe segment, falling back to the layer base. Import compares each PSD run's
size and fill colour when coalescing characters, and writes `size` and `color`
on every emitted segment. This keeps per-run overrides across
document → PSD → document without changing the recipe schema (both fields are
already optional in projects).

Consequences: PSD text now round-trips per-run font, size, colour, bold,
italic, underline and strike. Warp/path text, per-character editing in the
native dialog, and IME parity remain open. Workspace 441 tests (app 71,
core 349, format 18, blend 3).

## ADR-041 — Native rich text is edited per run

Context: imported PSD/TySh text can carry many style runs per line, but the
native Text dialog only edited one base style and flattened the recipe to one
segment per line. Re-importing untouched text discarded that structure.

Decision: add a `Text Runs` modal (`Edit runs…` from the Text dialog) backed by
`TextRunsDraft`. It parses the active layer's `text_data.lines` into editable
rows with text, font, size, colour, bold, italic, underline and strike, plus
add/remove run and add-line controls. Apply builds one `RunStyle` per row,
rasterizes the whole layer through cosmic-text rich text (`rasterize_runs`), and
writes the same run structure back to the recipe. The edit is one
whole-document `HistoryEntry` labelled "Edit Text Runs". The Text dialog now
closes when the runs editor opens so only one modal is active.

Consequences: per-run text survives native edit → PSD → native import and the
recipe keeps optional `size`/`color` overrides. This is per-run, not
per-character: there is no caret-level selection model or IME commit handling
yet, so those remain wave-5 work. Workspace 446 tests (app 76, core 349,
format 18, blend 3).

## ADR-042 — Brush scattering is exposed through `dab_variation`

Context: `guazzo-core::brushsettings` already modelled scattering (count,
scatter, jitter) and `dab_variation`, but the native toolbar only exposed
size/hardness/opacity/flow, so scattered strokes could not be authored.

Decision: add `brush_scatter` (0–100) and `brush_count` (1–20) sliders to the
brush row. Painting builds a `BrushSettings` with those two fields and calls
`dab_variation` once per input point, stamping each returned dab with its own
position, radius, colour and alpha. The random source is seeded from the point
coordinates so retries and tests are deterministic. Pencil keeps the binary
rim and ignores scatter; eraser uses the same scatter path.

Consequences: scatter is tool-level, not a full Brush Settings dialog — shape
dynamics, texture, dual brush, colour dynamics, transfer and pose remain
unexposed. The default count stays 1, matching the original bar where moving the
Scatter slider alone offsets the single dab. Workspace 446 tests (app 75).

## ADR-043 — Shift constrains shape drags

Context: the shape tool accepted any drag corner, so rectangles and ellipses
could not be drawn square/circular and lines had no 45° snap.

Decision: `constrained_shape_end(kind, start, end)` squares the drag for
rectangle, rounded rectangle and ellipse (largest axis, sign preserved), and
snaps lines to horizontal, vertical or 45° depending on which projection is
within a 2:1 ratio. The canvas drag preview and the release apply both use the
helper when Shift is held. Polygon/star keep the raw corner.

Consequences: matches the familiar Shift-constrain behaviour without changing
stored shape specs or history. Workspace 446 tests (app 76).

## ADR-044 — Whole-app recording and facade replay are in place

Context: ADR-011 required a whole-app recording and an ADR-007 facade replay
before the TypeScript engine can be deleted, but the workspace had no CLI and
`rust/app-cases/` was empty. Only `blend-rs` was gated, so there was no
end-to-end check that the hand-ported Rust engine matches the browser engine.

Decision: add a deterministic headless driver, `scripts/engine-cli.mjs`, with
two backends over one scenario JSON. The `ts` backend drives the real browser
engine classes (`Document`, `TileGrid`, `serializeProject`, `deserializeProject`,
`cloneLayerContents`) in Node; the `wasm` backend drives the hand-written Rust
facade (`guazzo-wasm::Engine`) built from `guazzo-core`. Every step prints a
canonical line with document size, flattened layer metadata from the project
JSON, active flat index, the SHA-256 of the composited RGBA frame, and the
history labels. Three scenarios (`blank-document`, `layers-basic`,
`history-undo-redo`) are embedded as `files` in `rust/whole-app.inputs.jsonl`
and recorded into `rust/app-cases/` as trycmd cases via
`rust-anything app record . --inputs rust/whole-app.inputs.jsonl --no-traps`.
The runner accepts both the literal `@scenario.json` argument used at record
time and the staged path that trycmd substitutes at replay time; the facade
build's leading `--backend wasm` takes precedence over the recorded one.
The facade is verified with `rust-anything app replay . --build "node
scripts/engine-cli.mjs --backend wasm"`, and `rust-anything app front-door .`
scaffolds the Rust binary that delegates to the original until units are wired.

Two real parity defects surfaced through the driver:

- The driver passes a repeated RGBA buffer to `Engine::fill_rect`, because the
  TypeScript `fillRect(x, y, w, h, rgba)` repeats one colour while the Rust grid
  primitive consumes a full `w*h*4` buffer. This is a driver-side adaptation.
- `guazzo_core::document::duplicate_layer` renamed a copy to `"<name> copy"`,
  while the original `duplicateActiveLayer` preserves the source name through
  `cloneLayerContents`. The rename was removed from the core and the WASM
  facade rebuilt; this is an engine parity fix covered by the recorded cases.

Consequences: recording, original replay, facade replay and front-door replay
are all 3/3; the front door's fallback rate is 100 %. `app lift` correctly
refuses: no unit is wired and all three cases still fall back. The harness
covers document, layer and history behaviour end-to-end, not painting, the tool
system, the browser UI, or the project/PSD writers. The rewrite goal therefore
stays open: widening the narrow browser bridge, gating and wiring units, and
recording more whole-app scenarios remain required before the TypeScript engine
can be removed.

## ADR-045 — First unit wired into the front door

Context: ADR-044 created the front door, but every case still fell back to the
original and `app lift` refused. Only `blend-rs` passes `gate`, so it is the
first candidate for `rust-anything app wire`.

Decision: register a `blend` subcommand in `rust/app/src/cli.rs` and in the
front door's `commands` list, then wire `blend-rs` to it. The generated glue
(`rust/app/src/units/blend.rs`) parses mode/src/dst/x/y and calls
`blend_rs::port::blend_pixel` directly, printing the same canonical line as the
recording driver. A fourth recorded case, `blend-multiply`, covers it. The CLI
accepts `blend` before any `--backend` flag, so the facade replay can run the
same case against `blend_rs` in WASM. The CLI also had to stop discarding
`argv[0]` when no `--backend` flag is present.

Consequences: record, original replay and facade replay are 4/4; the front door
replay is 4/4 with fallback rate down from 100 % to 75 % (3/4). Setting
`RUST_ANYTHING_UNIT_BLEND=original` restores a 100 % fallback rate, so the kill
switch works. `app lift` still refuses because three document/layer/history
cases fall back and only one unit is gated. The next checkpoint needs gated
units for document, layers and history before the TypeScript engine can be
removed.

Environment note: the workspace write policy only permits this binary to write
inside the workspace or the approved temp root. `rust-anything` puts its
fallback log in a fresh temp directory outside those roots, so a replay run
from the main checkout reports `fallback rate: not reported by this build` and
`app lift` refuses with `the front door does not report its fallbacks`. The
75 % figure was measured in a linked worktree under the approved temp root,
where the same front door writes that log normally. This is a sandbox
limitation, not a change in front-door behaviour; record/replay/facade all pass
4/4 in both checkouts.

## ADR-046 — Scenario unit closes the recording lift

Context: ADR-045 wired `blend` but the three document/layer/history cases still
fell back, so `app lift` refused. The whole-app harness needed a gated unit for
the scenario runner itself.

Decision: extract a faithful TypeScript oracle, `engine-scenario.ts`, from the
driver and bridge it as a `wasm` unit named `scenario-rs`. The port in
`rust/scenario-rs/src/port.rs` replays `new`/`add_above`/`fill`/`visible`/
`locked`/`blend`/`move`/`select`/`duplicate`/`delete`/`flatten`/`undo`/`redo`
over `guazzo-core`, mirrors the snapshot history, and prints the same canonical
lines with the composite SHA-256 and layer summaries. Five cases are recorded
with `--count 0`: the three real scenarios plus `bad-op` and `bad-index` error
cases. Generated string traps had to be disabled because one trap's recorded
error text made `rust-anything record` fail with `unexpected end of hex escape`.
The port originally appended `" copy"` to duplicated layer names; that was
removed to match the original `cloneLayerContents` parity fix from ADR-044.

Recorded scenario args now start with a `scenario` subcommand, so the front door
can route them: `rust/app/src/cli.rs` declares `scenario <file>` and makes
`--backend` global with an optional value. `rust/app/src/units/scenario.rs`
strips a leading `@` from the trycmd-staged path, reads the scenario and calls
`scenario_rs::port::run_scenario`. Both units are wired into `rust/app` with
their kill switches intact.

Consequences: `scenario-rs` passes `gate` (5/5 cases, 376 Rust lines for 4317 TS
lines); `blend-rs` still passes gate at 3326/3326. Record, original replay,
facade replay and front-door replay are 4/4 in the main checkout. In the linked
worktree, where the fallback log is writable, front-door replay reports
**0.0 % fallback (0/4)** and `rust-anything app lift` passes every check:
per-unit fmt/clippy/tests, front-door fmt/clippy/tests, CI trycmd replay,
wasm32/macOS/Linux cross-checks, assets, and 4/4 replay of the lifted binary
with no fallback path left. The lift was executed on a worktree copy; the main
checkout's front door deliberately keeps its units and fallback/kill switches
so the original TypeScript engine stays runnable. This proves the recording
pipeline end-to-end for the narrow CLI facade only — painting, tools, the
browser UI and the project/PSD writers are not yet recorded, so the rewrite
goal remains open. Workspace tests are now 456 (blend 3, app 76, core 358,
format 18, scenario 1); browser CI remains 79 files / 818 tests.
## ADR-047 — Geometry operations join the whole-app recording

Context: ADR-046 proved the recording/lift pipeline with document, layer and
history scenarios plus one blend command. Rotation, mirroring, canvas size,
crop and trim were still outside the recorded surface, and
`guazzo-wasm/test-engine.cjs` still expected the pre-ADR-044 `" copy"` suffix
on duplicated layer names.

Decision: extend `engine-scenario.ts`, `scenario-rs::port` and both backends of
`scripts/engine-cli.mjs` with `rotate`, `flip`, `canvas`, `crop` and `trim`.
A new scenario, `rust/app-scenarios/geometry-and-trim.json`, exercises all five
on a 12×10 document with a filled rectangle. `Engine::crop(x, y, width, height)`
was added to `guazzo-wasm` and both node/web bundles rebuilt. Whole-document
geometry operations set the active layer to the last layer and reset the mirrored
history, matching `Engine::swap_document`, instead of pushing a history label.
The stale duplicate-name expectation in `test-engine.cjs` was corrected to the
ADR-044 parity result (`['Background', 'Source', 'Source']`).

Consequences: `scenario-rs` is gated at 6/6 cases (450 Rust lines for 4604 TS
lines); `rust/app-cases/` now holds 5 cases. Record, original replay, WASM
facade replay and front-door replay are all 5/5. In the linked worktree the
front door reports 0.0 % fallback (0/5) and `app lift` passes every check on a
lifted copy. `cargo test --workspace` = 456, browser CI = 79 files / 818 tests,
WASM conformance = 79/79 byte-identical and the engine smoke passes. The goal
remains open: painting, tools, browser UI and project/PSD writers are not yet
recorded, and the browser bridge, text/IME, PSD vectors and packaging remain.
## ADR-048 — Painting dabs join the whole-app recording

Context: ADR-047 proved geometry operations through the facade, but painting and
the tool system still had no recorded cases, and the lift had never exercised a
per-pixel edit with undo/redo. The original `stampDab` and Rust `stamp_dab` are
hand-ported equivalents, but they round alpha differently for soft edges
(JavaScript keeps a float, Rust rounds to u8), which would make a fuzzy dab
diverge for reasons unrelated to the port.

Decision: record a `paint-and-erase` scenario with three hard dabs — two opaque
`normal` stamps and one `clear` eraser — followed by undo/redo. Hardness and
alpha are pinned to 1 so every covered pixel is exactly opaque or cleared and
the two engines agree byte for byte. `engine-scenario.ts` gains a `dab` op that
records a `Paint` history entry; `scenario-rs` mirrors it through
`guazzo_core::paint::stamp_dab`; `engine-cli.mjs` drives it in both the TS and
WASM backends. `guazzo-wasm::Engine::dab(x, y, radius, color, mode)` was added
to stamp into the active layer and push a matching `Paint` history entry, so
the WASM facade's undo/redo transcript matches the TS mirror; the node and web
bundles were rebuilt.

Consequences: `scenario-rs` records 7 cases (2 deliberate errors), builds and
passes `diff` 7/7 and `gate` (479 Rust lines for 5242 TS lines, 0.1x). The app
has 6 recorded cases and replays 6/6 against the original engine, the WASM
facade and the front door. In the linked worktree the front door reports 0.0 %
fallback (0/6) and `app lift` again passes every check on a lifted copy; the
main checkout keeps its kill switches and fallback path. Soft-edge dabs, the
brush session/tool system, selections and UI commands remain unrecorded, so
the rewrite goal is still open. Workspace tests stay at 456; browser CI stays
at 79 files / 818 tests and WASM conformance at 79/79 byte-identical cases.
## ADR-049 — Browser brush dabs run through Rust when stable

Context: ADR-016 kept the browser bridge narrow and ADR-048 added `Engine::dab`
for the recording harness, but the browser brush still called `stampDab` in
TypeScript. The drag path always passes an identity ellipse object and a float
alpha, while the Rust `stamp_dab` rounds alpha to a u8, so routing every dab
would change pixels.

Decision: preload the WASM module at import time in `src/engine/wasm.ts` when
`?engine=wasm` is active and cache the module on `globalThis`. In
`src/engine/paint.ts`, a synchronous `dabWithWasm` helper builds a one-layer
temporary `Document` from the target `TileGrid`, serializes it, calls
`Engine::dab` on the active layer, deserializes the result and copies the full
buffer back with `readRect`/`writeRect`, freeing the engine in `finally` and
returning false on any error. `stampDab` takes that route only for hard dabs:
hardness 1, alpha 1, mode `normal` or `clear`, no clip/stretch/pattern/mask/
dual/texture/noise/wetEdges/hard extras, and either no ellipse or an identity
ellipse (angle 0, ratio 1). Everything else keeps the original TypeScript path,
so the fallback contract is unchanged and no protected `main.ts` code was
edited.

Consequences: a real headless Edge run on `index.html?engine=wasm` with the
Hardness slider at 100 and one pointer stroke reported 14 calls into
`Engine.prototype.dab`, a loaded module, and no `Rust engine unavailable`
notice. `node scripts/build-desktop.mjs` rebuilt the single-file bundle and
dist adapter (version lockstep 1.18.9 × 4, 198-input receipt); browser CI is
79 files / 818 tests green, `cargo test --workspace` is 456 pass,
`node test-engine.cjs` is `wasm engine smoke: ok`, and WASM conformance is
79/79 byte-identical. The route covers hard brush/eraser dabs only; soft
brushes, textures and masked/clipped strokes still run in TypeScript. The
rewrite goal remains open.
## ADR-050 — Project-JSON round-trip joins whole-app recording

Context: ADR-047/048 recorded geometry and painting, but the project/PSD
writer still had no whole-app case. TS `psd.ts` exports only a reader, and
`scenario-rs` has no `guazzo-format` dependency, so a PSD writer case would
have required new wasm-bindgen boilerplate without a browser path.

Decision: add `save` and `load` scenario ops over the native project format
(`io.ts::serializeProject` / `deserializeProject`). `save` captures the
canonical project JSON and resets history; `load` deserializes it, selects the
last layer and resets history. The ops were added to `engine-scenario.ts`,
`engine-cli.mjs` (TS and WASM backends) and `scenario-rs/src/port.rs`. The WASM
backend initially kept Engine history across `save`, which diverged from the
TS oracle; it now recreates the Engine via `Engine.from_project_json(json)` so
history resets and the active layer becomes the last layer. Scenario
`project-roundtrip.json` (new 12×9, add/fill Red, save, add/fill Blue, load,
undo, save, redo) was recorded as an eighth unit case and seventh app case.

Consequences: scenario-rs gate passes behavior 8/8 (503 Rust lines / 5314 TS
lines), blend-rs remains 3326/3326, and original plus facade replay are 7/7
in the main checkout. In the linked worktree the front door replays 7/7 with
fallback 0.0 % (0/7) and `app lift` passes every check, producing a pure Rust
binary while leaving the original JavaScript engine untouched. PSD byte-exact
writer recording remains future work; project JSON is the format exercised
here. The rewrite goal stays open.

## ADR-051 — Canonical character spans preserve per-run size and colour

Context: the recipe stores text as `TextSeg` runs with no character offsets; PSD
style runs and DOM selections use UTF-16 offsets while cosmic-text uses UTF-8
byte ranges. The browser seed (`segSpanHtml`) dropped per-run `size` and `color`,
so re-editing text silently lost those overrides. Native per-run editing had no
range-restyle or surrogate-safe conversion helper.

Decision: add `guazzo-core::textspans` with pure JSON helpers `utf16_len`,
`char_to_utf16_offset`, `utf16_to_char_index` (an offset inside a surrogate pair
snaps to the start of that scalar), `split_line`, `coalesce_line`,
`coalesce_lines` and `restyle_range`. Mirror the same API in
`src/engine/textspans.ts`. `restyle_range` splits at the requested character
range, applies a style patch to the middle and coalesces equal adjacent styles.
Fix `src/ui/textseed.ts` so `segSpanHtml` emits safe `font-size`/`color` inline
styles and `seedHasSpans` detects those overrides. Register
`dist/engine/textspans.js` in `scripts/single-file.mjs`.

Consequences: five Rust unit tests and five mirrored TypeScript tests cover
surrogate pairs, CJK, split boundaries, range restyle and idempotent coalescing;
no recipe schema change is needed because one character can be one segment.
IME commit wiring into the protected `src/main.ts` remains blocked without an
indirect route, and a custom caret/range widget is still future work. Workspace
tests rise to 461 (core 363) and browser CI to 80 files / 823 tests. The rewrite
goal stays open.
## ADR-052 — Native per-character range restyle

Context: ADR-051 added canonical character-span helpers in `guazzo-core` and a
TS mirror, but the native Text Runs dialog still edited whole runs only. IME
cannot be wired into the protected browser `src/main.ts`, so the verifiable
next step was to make the native editor use the span helpers.

Decision: add `restyle_line`/`restyle_from`/`restyle_to`/`restyle_bold` to
`TextRunsDraft` and a sibling `apply_style_range` method in `guazzo-app`. It
converts `TextRunRow` lines into `serde_json::Value` segment objects, calls
`guazzo_core::textspans::restyle_range`, parses the result back into
`TextRunRow`, and delegates to `apply_text_runs` so the edit is one
whole-document `Edit Text Runs` history entry. The modal exposes a line/start/
end spinner trio, a bold checkbox and a `Restyle range` button. Two tests cover
it: a native test restyles `world` inside `hello world` as bold, and a PSD test
round-trips `A😀B` with a bold emoji and checks UTF-16 style-run lengths.

Consequences: per-character style coverage is now expressible and testable in
the native editor and across PSD without changing the recipe schema (still one
segment per style, no offset field). IME preedit/commit handling and a true
caret-level editor remain open, and the browser IME hook is blocked by the
protected `src/main.ts` until an indirect route exists. Workspace tests are
now 463 (blend 3, app 77, core 363, format 19, scenario 1); browser CI remains
80 files / 823 tests.
## ADR-053 — IME commits are guarded without editing the protected shell

Context: the browser text editor is created in `src/main.ts`, a protected file that
must not be edited. Its Enter/Escape and blur handlers commit unconditionally, so an
IME composition can be committed mid-preedit and preedit DOM can be flattened into a
recipe by `collectSegs`.

Decision: add a safe `src/ui/textedit.ts` with a testable `shouldSuppressCommit`
predicate (`isComposing`, keyCode 229, or an internal composing flag), composition
lifecycle helpers and a blur-suppression helper. `src/ui/textseed.ts` — already
imported by `src/main.ts` for seed HTML — installs document-level capture listeners
at module load when `document` exists: compositionstart/update mark a composition;
compositionend clears it on a microtask so the trailing keydown is still suppressed;
a capturing keydown prevents default and stops immediate propagation while composing;
focusout is likewise suppressed when the related target is an options control.
`src/ui/tests/textedit.test.ts` covers the predicate and lifecycle; the single-file
order list includes `dist/ui/textedit.js`.

Consequences: no protected file was edited, and no preedit text can reach
`collectSegs` or a history entry. The guard suppresses commits during composition
only; a full preedit buffer and per-character caret rendering in the browser editor
remain future work. Browser CI is 81 files / 826 tests; the workspace has 463 Rust
tests and the desktop single-file build stays deterministic at version 1.18.9.
## ADR-054 — Image Size joins whole-app recording

Context: ADR-050/052 expanded the recording harness to project JSON, geometry,
painting and spans, but Image Size (resample every layer to a new canvas) was
still exercised only in unit tests, not through the recorded facade.

Decision: add a `resize` step to `engine-scenario.ts`, the gated `scenario-rs`
port and both backends of `scripts/engine-cli.mjs`. It calls
`resizeDocument`/`guazzo_core::resize::resize_document`/`Engine::resize`, sets
the active layer to the last layer and resets history, matching the other
whole-document operations. Scenario `image-resize.json` (new 12×9, add Red,
fill red, resize to 18×12, undo) is embedded as the eighth whole-app case.
Reapplying the ADR-050 WASM-save safeguard proved necessary: the facade's
`case "save"` had lost its engine recreation, so `project-roundtrip` regressed
until the save step again freed the engine and rebuilt it from project JSON to
reset history.

Consequences: `scenario-rs` gate passes 9/9 (487 Rust lines / 5377 TS lines);
`blend-rs` remains 3326/3326. App record and both replays are 8/8 in main. The
linked worktree's front-door replay is 8/8 at **0.0 % fallback (0/8)** and
`app lift` passes every check on a lifted copy; the main checkout keeps its
units and kill switches. No protected TypeScript files were edited. Workspace
tests remain 463 and browser CI remains 81 files / 826 tests. The goal stays
open: PSD vector shapes, a broader browser bridge/tool recording and
verified/signed macOS/Linux packaging remain outstanding.
## ADR-055 — PSD vector masks round-trip as layer path data

Context: the Rust PSD bridge imported and exported fills, text and effects but
dropped vector-mask bezier geometry; a shape layer flattened on round-trip.
The vendored ag-psd already has a canonical `vmsk` codec, but the facade never
read or wrote it.

Decision: add `Layer.vector_paths: Option<serde_json::Value>` to guazzo-core and
convert `LayerVectorMask` to/from a canonical JSON recipe in
`guazzo-format/src/psd.rs` (flags plus paths with open/operation/fillRule/knots
`[x0,y0,x1,y1,x2,y2,linked]`). Include `vector_mask.is_some()` in the import
presence guard so mask-only shape layers are kept, restore `vector_paths` on
import and set `info.vector_mask` on export. Two tests assert that a `vmsk`
section carrying a closed two-knot path or an open Subtract/EvenOdd path is
written into the PSD bytes and that `psd_to_document` still imports the file
with an unchanged composite. They deliberately do not assert geometry back out
of `psd_to_document`: the vendored reader drops `vmsk` during import. No
vendored file was edited, so ADR-037 is unaffected.

Consequences: PSD bezier geometry now survives Document -> PSD bytes, but
full geometry round-trip through `psd_to_document` is not yet proven and must
not be claimed as complete. The vendored reader needs a fix before the exit
criterion is met. The vendored writer also hard-codes doc_size 1.0, so knots
are raw 8.24 fixed-point rather than Photoshop document fractions; PS-placed
paths will not land at identical pixels without a vendor patch and a new ADR.
`vscg`/`vstk` remain partial, so Photoshop may not treat the result as an
editable shape.
Workspace tests are 465 (blend 3, app 77, core 363, format 21, scenario 1);
browser CI is 81 files / 826 tests; clippy is clean.

## ADR-056 — Rect selection and Delete join whole-app recording

Context: ADR-011 requires the whole app to be recorded before the TypeScript
engine can be deleted. The hand-ported TS/Rust selection APIs are equivalent
for hard rectangles, so Delete-under-selection is the next tool-system command
that can be checked end to end without changing the protected browser shell.

Decision: add `select_rect` and `erase_selection` ops to `engine-scenario.ts`,
`rust/scenario-rs/src/port.rs` and both backends of `scripts/engine-cli.mjs`.
The TS oracle keeps a `SelectionMask` in the backend and calls `clearMasked`;
the gated Rust port calls `SelectionMask::select_rect` and `clear_masked`.
`guazzo-wasm::Engine` gains `select_rect` and `clear_selection`, stores the
mask on the engine, and records the pixel change as one `Delete` history entry.
Selection state is deliberately not serialised into the project JSON or the
mirror history; it is tool state, not document state, in this recording.

Scenario `selection-clear` (12x9, fill red, select 3,2 5x4, erase, undo) proves
the path: the erase step changes the composite hash, the undo restores the
fill hash exactly, and both the TS and WASM backends emit the same transcript.

Consequences: `scenario-rs` gate passes 10/10 (541 Rust lines / 5605 TS lines);
`blend-rs` stays 3326/3326. App record and both main replays are 9/9. The
linked worktree's front-door replay is 9/9 at **0.0 % fallback (0/9)** and
`app lift` passes every check on a lifted copy; the main checkout keeps units
and kill switches. Workspace tests are 465 (core 363, app 77, format 21, blend
3, scenario 1), browser CI is 81 files / 826 tests, WASM conformance is 79/79,
and the wasm engine smoke passes. The goal remains open: broader browser
bridge/recording and verified, signed macOS/Linux bundles.

## ADR-057 — Vendored `vmsk` alias fix completes PSD vector round-trip

Context: ADR-055 added PSD vector-mask read/write, but its tests only asserted
that a `vmsk` section was written; full geometry read-back was explicitly left
unproven. Strict-mode diagnosis showed the reader never invoked the vector
handler: `additional_info/mod.rs` registered the reverse read alias
`("vmsk", "vsms")` while `HANDLERS` registers only `vmsk`, so `group_for_key`
resolved `vmsk` to an unregistered key and returned `None`. The layer reader
silently skipped the section because group-handler errors are swallowed unless
`throw_for_missing_features` is set.

Decision: keep only the `("vsms", "vmsk")` alias and remove the reverse entry.
This is a one-line extension of the focused vendored patch in the same
additional-info group module (ADR-036/037); no other vendored file changed.
Strengthen both format tests to assert geometry after `psd_to_document`: a
closed two-knot path with flags, boolean operation, fill rule, knot coordinates
within 1e-2 and linked bits, plus an open Subtract/EvenOdd path with invert.

Consequences: bezier geometry now round-trips Document -> PSD bytes -> Document,
not just into the bytes. Both tests pass; `cargo fmt` and
`cargo clippy --workspace --all-targets -- -D warnings` are clean;
`cargo test --workspace` is 465 pass (core 363, app 77, format 21, blend 3,
scenario 1) and browser CI is 81 files / 826 tests. Remaining caveats from
ADR-055 still apply: the vendored writer hard-codes doc_size 1.0, so knots are
raw 8.24 fixed-point rather than Photoshop document fractions, and `vscg`/`vstk`
are partial, so Photoshop may not treat the result as an editable shape. The
goal stays open: broader browser bridge/recording and verified, signed
macOS/Linux bundles.

## ADR-058 - The PSD writer joins whole-app recording

**Context.** ADR-011 still required recording the project/PSD writers. The
TypeScript PSD builder is `src/engine/psdexport.ts::buildPsdForExport` plus
ag-psd JS for bytes; the Rust writer is `guazzo-format::psd::document_to_psd`.
ADR-004 requires semantic PSD parity, so raw PSD bytes must not enter the
recorded transcript.

**Decision.** Added a read-only `psd_roundtrip` op to all three harness layers
(`engine-scenario.ts`, gated `scenario-rs`, `scripts/engine-cli.mjs` TS and
WASM backends). Each backend writes a PSD with its own writer, reads it back with
its own reader, and emits `psd=WxH:<flattened layer summary>:<sha256 imported
composite>` as a suffix on that step's canonical line. `guazzo-wasm::Engine`
gained `project_psd_bytes()` (`&self`, no history change). Both crates now
depend on `guazzo-format`.

**Lift fix.** `rust-anything app lift` rewrites path dependencies to registry
versions in its copy, so a lifted `guazzo-format` compiled against unpatched
crates.io ag-psd and failed three vendored-feature tests. The patched ag-psd was
moved from `rust/vendor/ag-psd` to
`rust/guazzo-format/vendor/ag-psd` (the ADR-037 patch location was updated),
and the three tests that assert vendored records are behind a `vendored-psd`
Cargo feature enabled by `guazzo-app`. The main workspace still runs them; a
lifted copy runs the other 18 and passes.

**Consequences.** Ten app cases, eleven gated unit cases; `scenario-rs` gate
11/11, `blend-rs` 3326/3326; original, WASM facade and front-door replay 10/10
at 0.0 % fallback (0/10); `app lift` passes every check on a worktree copy;
workspace 723 tests (ag-psd 258, blend 3, app 77, core 363, format 21, scenario
1, wasm 1); browser CI 81 files / 826 tests. Goal remains open: browser
tool-system/UI recording and verified/signed macOS/Linux bundles.

## ADR-059 - Rect-selection Delete runs through Rust in the browser

**Context.** ADR-056 records hard rectangular selection clears in the whole-app
harness and `guazzo-wasm::Engine` already exposes `select_rect`/`clear_selection`,
but the browser's Delete-under-selection still called the TypeScript
`clearMasked` directly. `src/main.ts` is protected and cannot be edited.

**Decision.** Route only the case the Rust engine can represent exactly. A safe
new helper in `src/engine/mask.ts` detects a solid, binary rectangular selection
by scanning the allocated mask tiles; if it is a hard rect and the preloaded WASM
module from ADR-049 is available, it builds a temporary one-layer `Document`
from the target `TileGrid`, serializes it, calls `Engine::select_rect` +
`Engine::clear_selection` on a fresh engine, then copies the pixels back with
`readRect`/`writeRect`. Feathered or non-rectangular masks, or any error, fall
back to the original TypeScript loop.

**Consequences.** Headless Edge on `index.html?engine=wasm`: marquee drag plus
Delete produced `{"clearCalls":1,"selectCalls":1,"notice":false,"hint":""}`
with no `Rust engine unavailable` notice. `src/main.ts` was not edited.
`node scripts/build-desktop.mjs` rebuilt the single-file bundle at version
lockstep 1.18.9; `node scripts/ci.mjs` = 81 files / 826 tests;
`cargo test --workspace` = 723 pass; clippy exit 0. Goal remains open: soft
brushes, the rest of the tool system, and verified/signed macOS/Linux bundles.

## ADR-060 - Paint Bucket joins whole-app recording

**Context.** The tool system was the largest remaining recording gap. TypeScript
`src/engine/flood.ts` and `guazzo-core::flood` are hand-ported equivalents, so a
hard-colour bucket fill can be compared byte-for-byte through the harness.

**Decision.** Added a read-only `flood` op to all three recording layers:
`engine-scenario.ts` (TS oracle imports `floodFill`), the gated `scenario-rs`
port (`guazzo_core::flood::flood_fill` with `FloodOptions`) and
`scripts/engine-cli.mjs` (TS module plus WASM facade). Added
`Engine::flood(x, y, color, tolerance, contiguous)` to `guazzo-wasm`, which
stamps the region and pushes a `Paint Bucket` history entry. Scenario
`bucket-fill.json` fills a red rectangle on a white 12x9 document, floods a
connected region blue at tolerance 0, then undoes.

**Consequences.** Eleven app cases, twelve gated unit cases; `scenario-rs` gate
12/12 (606 Rust lines / 8036 TS = 0.1x), `blend-rs` 3326/3326; original, WASM
facade and front-door replay 11/11 at 0.0 % fallback (0/11); `app lift` passes
every check on a worktree copy; workspace 723 tests; browser CI 81 files / 826
tests; test-engine ok and conformance 79/79. Goal remains open: browser
UI/tool-system recording beyond bucket fill, and verified/signed macOS/Linux
bundles.

## ADR-061 - Magic Wand joins whole-app recording

**Context.** Rect selection and Paint Bucket were recorded, but the wand family
of selection tools was not. TypeScript `magicWand`/`sampleGrid` and
`guazzo-core::flood::magic_wand`/`sample_grid` are hand-ported equivalents,
including the one-pixel 128-alpha antialias fringe.

**Decision.** Added a read-only `wand` op to all three harness layers:
`engine-scenario.ts`, the gated `scenario-rs` port (using `RegionOptions` and
`magic_wand`), and `scripts/engine-cli.mjs` (TS module plus WASM facade).
Added `Engine::magic_wand(x, y, tolerance, contiguous, antialias)` to
`guazzo-wasm`, which stores the resulting `SelectionMask` for the existing
`clear_selection` op. Scenario `magic-wand-delete.json` floods a red rect,
selects it with the wand at tolerance 0 with antialiasing on, erases the
selection and undoes.

**Consequences.** Twelve app cases, thirteen gated unit cases; `scenario-rs`
gate 13/13 (631 Rust lines / 8047 TS = 0.1x), `blend-rs` 3326/3326; original,
WASM facade and front-door replay 12/12 at 0.0 % fallback (0/12); `app lift`
passes every check on a worktree copy; workspace 723 tests; browser CI 81
files / 826 tests; test-engine ok and conformance 79/79. The 128-alpha fringe
matches byte-for-byte between the TS oracle and Rust port. Goal remains open:
browser UI/tool-system recording beyond wand and bucket fill, and
verified/signed macOS/Linux bundles.

## ADR-062 - Gradient fills join whole-app recording

**Context.** Bucket fill and Magic Wand were recorded, but gradient fills —
another distinct tool family — were only covered by the 79-case WASM
conformance suite, not by the whole-app harness.

**Decision.** Added a read-only `gradient` op to all three harness layers:
`engine-scenario.ts` (TS oracle imports `fillGradient`), the gated
`scenario-rs` port (builds a `guazzo_core::gradient::GradientSpec` from the
JSON spec), and `scripts/engine-cli.mjs` (TS module plus WASM facade).
Added `Engine::gradient(x, y, w, h, spec_json)` to `guazzo-wasm`, which
parses the same JSON-shaped spec and pushes a `Gradient linear` history
entry. Scenario `gradient-fill.json` paints a linear red-to-blue gradient over
a white 12x9 document and undoes.

**Consequences.** Thirteen app cases, fourteen gated unit cases;
`scenario-rs` gate 14/14 (698 Rust lines / 8127 TS = 0.1x), `blend-rs`
3326/3326; original, WASM facade and front-door replay 13/13 at 0.0 %
fallback (0/13); `app lift` passes every check on a worktree copy; workspace
723 tests; browser CI 81 files / 826 tests; test-engine ok and conformance
79/79. The gradient colour math matches byte-for-byte between the TS oracle
and Rust port. Goal remains open: browser UI/tool-system recording beyond
gradient, wand and bucket fill, and verified/signed macOS/Linux bundles.

## ADR-063 - Elliptical Marquee joins whole-app recording

**Context.** ADR-056 records rectangular selections and ADR-061 the Magic Wand,
but the elliptical marquee tool had no recorded op. TypeScript
`SelectionMask.selectEllipse` and `guazzo_core::mask::SelectionMask::select_ellipse`
are hand-ported equivalents (floor/ceil bounds, pixel-centre membership), so a
new op can be checked byte-for-byte with no schema change.

**Decision.** Add a read-only `select_ellipse` op to `engine-scenario.ts`, the
gated `scenario-rs` port and both `engine-cli.mjs` backends; expose
`Engine::select_ellipse(x, y, width, height)` on the WASM facade to store an
elliptical `SelectionMask` for the existing `clear_selection` op. Scenario
`ellipse-delete.json` fills a 12x9 canvas red, selects an ellipse, erases it
and undoes.

**Consequences.** Fourteen app cases, fifteen gated unit cases; `scenario-rs`
gate 15/15 (708 Rust lines / 8132 TS = 0.1x), `blend-rs` 3326/3326; original,
WASM facade and front-door replay 14/14 at 0.0 % fallback (0/14); `app lift` passes
every check on a worktree copy (604 generated files removed, original untouched).
The recorded transcript shows erase changing the composite hash from
`e76d9aa4...` to `61f95747...` with history `["Fill","Delete"]`, undo restoring
the original hash. Workspace 723 tests, clippy exit 0, browser CI 81 files /
826 tests, conformance 79/79. Goal remains open: browser UI/tool-system
recording beyond these tools and verified/signed macOS/Linux bundles.

## ADR-064 - Polygon lasso selection joins whole-app recording

**Context.** TS `SelectionMask.selectPolygon(points, winding)` and Rust
`SelectionMask::select_polygon(&[[f64; 2]], nonzero)` are hand-ported 4x4
supersampled equivalents, so a lasso/pen-style selection can be characterized
against the same generated pixels as the rect and ellipse marquees.

**Decision.** Add a read-only `select_polygon` op to `engine-scenario.ts`, the
gated `scenario-rs` port and both `engine-cli.mjs` backends. The WASM facade
exposes `Engine::select_polygon(points: Vec<f64>, winding: String)`; wasm-bindgen
rejects `Vec<Vec<f64>>`, so JavaScript flattens each point pair into one array
before the call. Scenario `polygon-delete.json` fills a 12x9 canvas red,
selects a four-point even-odd polygon, erases under it and undoes.

**Consequences.** Recorded transcript shows the erase changing the composite
hash from `e76d9aa4...` to `0d2ff5a0...` with history `["Fill","Delete"]`, then
undo restoring the original hash. Fifteen app cases / sixteen gated unit cases;
`scenario-rs` gate 16/16 (734 Rust lines / 8138 TS = 0.1x), `blend-rs` 3326/3326;
original, WASM facade and front-door replay 15/15 at 0.0 % fallback (0/15);
`app lift` passes every check on a worktree copy. Workspace 723 tests,
clippy exit 0, browser CI 81 files / 826 tests, conformance 79/79. Goal remains
open: browser UI/tool-system recording beyond these tools and verified/signed
macOS/Linux bundles.

## ADR-065 - Paint Bucket runs through Rust in the browser

**Context.** ADR-060 records Paint Bucket in the whole-app harness and
`guazzo-wasm::Engine::flood` implements the same hand-ported region grow, but
the browser's bucket tool still called TypeScript `floodFill` directly.
`src/main.ts` is protected. A targeted probe proved byte-identical transcripts
between the TypeScript oracle and the Rust facade at tolerance 32 (the browser
default) both contiguous and non-contiguous.

**Decision.** Route only the case the browser uses by default in safe
`src/engine/flood.ts`: no selection mask and a fully opaque colour. A helper
builds a temporary one-layer `Document` from the target `TileGrid`, serializes
it, calls `Engine::flood(x, y, rgba, tolerance, contiguous)` on a fresh engine,
copies the pixels back with `readRect`/`writeRect`, and returns the changed bbox.
Any other mask/opacity, or any error, falls back to the original TypeScript
region grow.

**Consequences.** Headless Edge on `index.html?engine=wasm`: selecting the
Paint Bucket tool and clicking the canvas produced
`{"floodCalls":1,"notice":false,"hint":""}` with no `Rust engine unavailable`
notice. `src/main.ts` was not edited. `node scripts/build-desktop.mjs` rebuilt
the bundle at version lockstep 1.18.9; `node scripts/ci.mjs` = 81 files / 826
tests; `cargo test --workspace` = 723 pass, clippy exit 0. Goal remains open:
the rest of the tool system/browser UI and verified/signed macOS/Linux bundles.

## ADR-066 - Browser Gradient tool runs through Rust

**Context.** ADR-062 records gradient fills in the harness and `guazzo-wasm::Engine`
already exposes `gradient(x,y,w,h,spec)`, but the browser's destructive Gradient
tool still called TypeScript `fillGradient` directly. `src/main.ts` is protected.

**Decision.** Route only unmasked gradients. A helper in safe `src/engine/gradient.ts`
builds a temporary one-layer `Document` from the target `TileGrid`, serializes it,
calls `Engine::gradient`, deserializes and copies the pixels back. Masked fills and
any error keep the TypeScript path. Parity was probed byte-for-byte through
`engine-cli` for both linear and radial specs, including a half-transparent
destination colour; the earlier mismatch was a probe typo (`width`/`height`
instead of the op's `w`/`h`), not an engine difference.

**Consequences.** Headless Edge on `index.html?engine=wasm`: the Gradient tool
selected by aria-label and dragged on the canvas produced
`{"gradCalls":1,"notice":false,"hint":""}` with no fallback notice.
`src/main.ts` was not edited. `node scripts/build-desktop.mjs` rebuilt the
bundle at lockstep 1.18.9; `node scripts/ci.mjs` = 81 files / 826 tests;
`cargo test --workspace` = 723 pass, clippy exit 0. Goal remains open: the rest
of the tool system/browser UI and verified/signed macOS/Linux bundles.

## ADR-067 - Shape tool joins the recording and the browser bridge

The Shape tool is now exercised end to end. A read-only `shape` op calls
`drawShape` in the TypeScript oracle, `guazzo_core::shapes::draw_shape` in the
gated `scenario-rs` port through a JSON-built `ShapeSpec`, and
`Engine::shape(spec_json)` in the WASM facade; all three emit the same
`Shape <kind>` history label. The `shape-tool` scenario draws a rectangle on a
12x9 document and undoes it. The recording now has sixteen app cases and
seventeen gated unit cases; scenario-rs gate is 17/17 and the front door replays
16/16 at 0 % fallback with a green lift on a lifted copy.

In the browser, safe `src/engine/shapes.ts` routes unmasked shapes through
`Engine::shape` with a serialize/copy-back helper; masked shapes and errors keep
the TypeScript path. Protected `src/main.ts` was not edited. A headless Edge run
on `index.html?engine=wasm` selected the Shape tool by aria-label and dragged on
the canvas: `{"shapeCalls":1,"notice":false,"hint":""}`, no fallback notice.
`node scripts/build-desktop.mjs`, `node scripts/ci.mjs` (81 files / 826 tests),
`cargo test --workspace` (723 pass) and clippy are green. Caveat: the route
covers unmasked shapes only; masked/clipped shapes remain in TypeScript.

## ADR-068 - Edit > Fill joins the recording and the browser bridge

A read-only `fill_plane` op now drives the native Fill command in the whole-app
recording: the TS oracle calls `fillPlane`, the gated `scenario-rs` port builds
`guazzo_core::plane::FillOptions` from JSON and calls `fill_plane`, and the WASM
facade exposes `Engine::fill_plane(rect_json, color_json, opacity, mode)`. JSON
strings are used because wasm-bindgen cannot expose `serde_json::Value` directly.
The `fill-command` scenario fills a 12x9 document and undoes it. Recording is now
seventeen app cases and eighteen gated unit cases; scenario-rs gate 18/18 and
main original/facade replay 17/17.

In the browser, safe `src/engine/plane.ts` routes unmasked fills through
`Engine::fill_plane` with a serialize/copy-back helper; masked fills and errors
stay in TypeScript. Protected `src/main.ts` was not edited. Headless Edge on
`index.html?engine=wasm` triggered Fill with Foreground (Alt+Backspace):
`{"fillCalls":1,"notice":false,"hint":""}`, no fallback notice. CI 81 files /
826 tests, workspace 723 pass and clippy exit 0. Caveat: masked fills and
fractional-opacity edge cases remain on the TypeScript path.

## ADR-069 - Move tool pixels join the recording and the browser bridge

A read-only `move_pixels` op snapshots the active layer and applies
`guazzo_core::r#move::apply_layer_move` with no mask, emitting a `Nudge` history
label. The TS oracle uses the hand-ported `snapshotGrid`/`applyLayerMove` pair;
the gated `scenario-rs` port uses the Rust pair; the WASM facade exposes
`Engine::move_pixels`. wasm-bindgen maps Rust `i64` to JS BigInt, so the facade
takes `i32` offsets and casts internally. The `move-pixels` scenario moves a
filled rect and undoes it: eighteen app cases, nineteen unit cases, gate 19/19,
main original/facade replay 18/18.

Safe `src/engine/move.ts` routes unmasked, non-release moves through
`Engine::move_pixels` with a serialize/copy-back helper; masked moves and the
final release frame stay in TypeScript. Protected `src/main.ts` was not edited.
Headless Edge on `index.html?engine=wasm` dragged the Move (V) tool:
`{"moveCalls":6,"notice":false,"hint":""}`, no fallback notice. CI 81 files /
826 tests, workspace 723 pass and clippy exit 0.

## ADR-070 - Refine Selection joins whole-app recording

The `refine` op exercises Select > Refine Selection in the recording harness.
The TS oracle calls `refineSelection` with `sampleGrid` of the active layer;
the gated `scenario-rs` port calls `guazzo_core::refine::refine_selection` with
the current `SelectionMask`; the WASM facade gained
`Engine::refine_selection(radius, feather, out_below, in_above)` to refine the
selection it already stores. No new browser route was added: the browser still
uses the TypeScript refine implementation, so the Rust path is covered by the
recording gate rather than by `?engine=wasm`.

The `refine-selection` scenario fills a rect, selects it, refines with radius 4
and feather 1, erases the selection and undoes. Recording is now nineteen app
cases and twenty gated unit cases; scenario-rs gate 20/20, main original/facade
replay 19/19, CI 81 files / 826 tests, workspace 723 pass, clippy exit 0,
conformance 79/79. Caveat: the browser Refine dialog is not yet routed through
Rust; the recorded op proves engine parity only.

## ADR-071 - Release 1.18.14, Windows and Linux bundles, macOS/signing deferred

Per user direction, the rewrite now tracks the newest release in
`D:\Downloads\Guazzo-v1.18.14` instead of the older 1.18.9 browser / 1.18.3
native versions. The downloaded folder was verified against `SHA256SUMS.txt`
(all 7 files OK; `RELEASE.json` reports commit `2f2891bf...`, built
2026-11-25, unsigned). `node scripts/bump.mjs 1.18.14` moved all four browser
version carriers to 1.18.14 (including one authorized `APP_VERSION` line in the
protected `src/main.ts`; the user's other edits were preserved), and
`rust/guazzo-app/Cargo.toml` was bumped to 1.18.14. `bump.mjs --check` reports
all four agree; `build-desktop.mjs` and CI (81 files / 826 tests) are green.

The Windows portable bundle was staged at
`rust/dist/Guazzo-1.18.14-windows-x64/` from the verified download and zipped to
`Guazzo-1.18.14-windows-x64.zip` (3,127,084 bytes, 8 files). Linux was built on
this machine in Docker (`rust:1.99-slim-bookworm`, Docker Engine 29.9.3, WSL2
available even though the local `bash.exe` relay is broken) by running
`rust/package-linux.sh` in-container: `Guazzo-1.18.14-linux-x86_64.tar.gz`
(8,338,304 bytes, SHA256 `da0e9564...`) with a valid ELF x86-64 `guazzo`,
`guazzo.desktop`, LICENSE, NOTICE and README. The binary starts and reaches the
window system, where it exits because the container has no DISPLAY/WAYLAND —
expected in headless CI.

The user has no macOS host and deferred code signing (cost), so macOS bundles
and signing are explicitly out of scope for now; this narrows the original
"all three platforms signed" exit criterion by user decision, not by completion.

## ADR-072 - Perspective Crop joins whole-app recording

The `perspective` op is read-only and exercises the perspective resampler in
all three recording layers: TS oracle (`perspectiveCrop`), gated `scenario-rs`
port (`guazzo_core::perspective::perspective_crop`) and the WASM facade
(`Engine::perspective(quad, out_w, out_h)`). The facade takes `i32` dimensions
to avoid wasm-bindgen's BigInt mapping for Rust `i64`, and the whole-document
result resets history and selects the last layer like the other geometry ops.
The `perspective-crop` scenario fills a rect on a 12x9 document, projects the
quad into a 16x12 document and undoes it; its transcript hash changes on the
projection and history resets to empty. Recording is now twenty app cases and
twenty-one gated unit cases, with scenario-rs gate 21/21 and original/facade
replay 20/20.

Two port bugs were caught by the recording: `all_layers()` yields `LayerId`
values directly (no `.id` field) and `MirrorHistory` has no `reset()` method
(whole-document ops assign a fresh `MirrorHistory::new()`). The scenario also
had to use `rgba`, `width` and `height` for the `fill` op. CI is 81 files /
826 tests, workspace 723 pass, clippy exit 0 and conformance 79/79.

## ADR-073 - Merge Down joins whole-app recording

The read-only `merge_down` op is mirrored in the TS oracle
(`mergeLayerInto` + `removeLayer`), the gated `scenario-rs` port
(`guazzo_core::Document::merge_down`) and the WASM facade
(`Engine::merge_down`). The `merge-down` scenario creates an Art layer over
Background, fills it red, merges down and paints a blue patch into the merged
layer; the transcript shows history `["Add Layer","Fill","Merge Down","Fill"]`
and the composite hash surviving the merge exactly. Recording is now 21 app
cases and 22 gated unit cases, with scenario-rs gate 22/22 and original/facade
replay 21/21.

An earlier version of the scenario ended with undo; the TS model restores the
upper layer as active while the WASM Engine restored the surviving Background
layer, so the active-index line differed. Rather than encode that ambiguity,
the scenario now verifies the merge result directly. `Engine::undo` and
`redo` also gained `sanitize_active()`, which falls back to the last layer
only when the stored active id no longer exists. CI 81 files / 826 tests,
workspace 723 pass, clippy exit 0, conformance 79/79.

## ADR-074 - Browser Magic Wand runs through Rust

The Magic Wand click now routes through the Rust/WASM engine while keeping the original TypeScript
region grow as a fallback. Safe `src/engine/flood.ts` gained `wandWithWasm`: it builds a temporary
one-layer Document from the already-sampled pixels, calls `Engine::magic_wand` with the same
clamped tolerance, contiguity and antialias flag, reads `Engine::selection_alpha()` and rebuilds a
`SelectionMask` with byte-identical coverage before computing the bbox. Any error returns undefined
and the TypeScript path runs. `src/main.ts` was not edited.

`guazzo-wasm::Engine` gained `selection_alpha()` (over `PixelMask::alpha_at`) so the browser can
reconstruct the antialiased 128-alpha fringe without exposing mask internals. The WASM node/web
bundles and the desktop bundle were rebuilt; version lockstep remains 1.18.14.

Parity: a 12x9 red-rect probe compared TS `magicWand(...).mask.alphaAt` with
`Engine::selection_alpha()` for all 108 pixels — 0 mismatches. Headless Edge on
`index.html?engine=wasm`, Magic Wand selected by aria-label and clicked on the canvas, reported
`{"wandCalls":1,"notice":false,"hint":""}` and `SMOKE PASSED`. The recorded `magic-wand-delete`
facade case remains byte-identical. Original and facade replay are 21/21; CI 81 files / 826 tests,
workspace 723 pass, clippy exit 0, test-engine ok, conformance 79/79. Harness stays at 21 app /
22 unit cases with 0 % front-door fallback on the lifted worktree copy. Goal remains open.

## ADR-075 - Browser Rectangular Marquee runs through Rust

Fresh, empty `SelectionMask.selectRect` calls now route through the preloaded WASM
module in safe `src/engine/mask.ts`: create `Engine.new(width, height)`, call
`select_rect`, read `selection_alpha()` and write the coverage back into the mask.
Additive/subtractive drags and any error stay on the original TypeScript path, so
existing selections and merge modes are unchanged. Parity probe: zero mismatches
between TS and Rust rect masks across four rectangles (fractional, full-canvas,
integer and out-of-bounds). Headless Edge on `index.html?engine=wasm` proved one
`select_rect` call with no fallback notice. Browser CI green 81 files / 826 tests,
`cargo test --workspace` 723 pass, clippy clean, conformance 79/79, original and
facade replay 21/21. Protected `src/main.ts` was not edited. Ellipse, lasso and
polygon selections still rasterise in TypeScript; this route covers hard rects.

## ADR-076 - Fresh elliptical marquee selections run through Rust

Safe `src/engine/mask.ts` now routes empty `SelectionMask.selectEllipse` calls through a sibling `selectEllipseWithWasm` helper: create `Engine.new(width, height)`, call `select_ellipse`, read `selection_alpha()` and copy coverage back with `setAlpha`. Additive/subtractive drags and any error stay on the original TypeScript rasteriser. The Rust core's pixel-centre ellipse membership is the same rule as TypeScript, so the route is byte-identical.

Parity probe: 5 ellipses (fractional, full-canvas, integer, out-of-bounds, tiny), 540 bytes, **0 mismatches**; one `select_ellipse` call was recorded for each routed mask. Headless Edge on `index.html?engine=wasm` selected Elliptical Marquee and dragged: `initial {"module":true,"notice":false,"canvas":true}`, `setup {"picked":"Elliptical Marquee (M)",...}`, `result {"ellipseCalls":1,"notice":false,"hint":""}`, `SMOKE PASSED`. Browser CI green 81 files / 826 tests; `cargo test --workspace` 723 pass; clippy exit 0; test-engine ok; conformance 79/79; original and facade replay 21/21. Version lockstep 1.18.14. Protected `src/main.ts` was not edited. Lasso and polygon selections still rasterise in TypeScript; this route covers fresh hard ellipse masks only.

## ADR-077 - Fresh lasso and polygon selections run through Rust

Safe `src/engine/mask.ts` gained `selectPolygonWithWasm` beside the rect/ellipse helpers. For an empty `SelectionMask.selectPolygon(points, winding)` it flattens the points to x/y pairs, calls the preloaded `Engine::select_polygon(points, winding)`, reads `selection_alpha()` and copies nonzero coverage back with `setAlpha`; the original TypeScript 4x4 supersampled rasteriser still handles additive/subtractive drags, degenerate paths and any error. Passing `winding` through keeps the Pen tool's nonzero paths distinct from the lasso's even-odd fill. No Rust edit or WASM rebuild was needed: the facade and core already implement the same rule.

Parity probe: 5 polygons (fractional, full-canvas, integer, self-intersecting, axis-aligned), 435 bytes, **0 mismatches**, 5 routed calls. Headless Edge on `index.html?engine=wasm` selected Lasso and dragged: `initial {"module":true,"notice":false,"canvas":true}`, `setup {"picked":"Lasso (L)",...}`, `result {"polyCalls":1,"notice":false,"hint":""}`, `SMOKE PASSED`. Browser CI green 81 files / 826 tests; `cargo test --workspace` 723 pass; clippy exit 0; test-engine ok; conformance 79/79; original and facade replay 21/21. Version lockstep 1.18.14. Protected `src/main.ts` was not edited. Soft/masked selections and additive/subtractive drags remain in TypeScript.

## ADR-078 - Colour Replacement brush runs through Rust and joins recording

Safe `src/engine/colourreplace.ts` gained `replaceColourWithWasm`: for unmasked strokes it builds a temporary one-layer `Document` from the target `TileGrid`, serializes it, calls the new `Engine::colour_replace(x, y, radius, hardness, target, colour, tolerance)` on the active layer (clip/mask none), deserializes and copies pixels back with `readRect`/`writeRect`, and frees the engine. Masked strokes, the session argument and any error stay on the original TypeScript implementation; browser undo still comes from `main.ts` snapshot commands, so `src/main.ts` was not edited. `Engine::colour_replace` pushes a `Replace Colour` history entry and was added to the WASM bundle; `#[expect(clippy::too_many_arguments)]` is scoped to the wasm-bindgen signature.

Recording: `colourreplace` ops were added to `engine-scenario.ts`, the gated `scenario-rs` port and `scripts/engine-cli.mjs` TS/WASM backends; scenario `colour-replace.json` (new 12x9, fill red, repaint at 6,4 with tolerance 5, undo) is the 22nd app case. A 5-case browser parity probe (integer, fractional, tiny, out-of-bounds, off-canvas), 2160 bytes, produced 5 routed calls and 0 pixel/box mismatches. Headless Edge on `index.html?engine=wasm` selected Colour Replacement and dragged: `initial {"module":true,"notice":false,"canvas":true}`, `setup {"instrumented":true,"picked":"Colour Replacement (Shift+Y) — drag to repaint one colour with the foreground","x":429.5,"y":397.5}`, `result {"calls":16,"notice":false,"hint":""}`, `SMOKE PASSED`.

Verification: scenario-rs `record --count 0` 23 cases, diff 23/23, gate passed (930 Rust lines / 9426 TS = 0.1x, behavior 23/23); `app record` 22 cases; original and WASM-facade replay 22/22; linked worktree front-door replay 22/22 at 0.0 % fallback (0/22) and `app lift` all checks pass on a lifted copy. `node scripts/ci.mjs` green 81 files / 826 tests; `cargo fmt` + `cargo test --workspace` 723 pass; `cargo clippy --workspace --all-targets -- -D warnings` exit 0; `test-engine.cjs` ok; conformance 79/79. Version lockstep 1.18.14. Goal remains open: remaining browser/tool-system recording and delivery work; macOS/signing deferred by ADR-071.


## ADR-079 — Background Eraser runs through Rust and joins recording

The browser Background Eraser now has a Rust path. Safe `src/engine/bgerase.ts` gained
`backgroundEraseWithWasm`: for an unmasked, unclipped dab it builds a temporary one-layer
`Document`, serializes it, calls `Engine::background_erase`, deserializes the result and copies
the pixels back; additive/subtractive drags and any error stay on the original TypeScript path.
The engine method stamps the active layer through `guazzo_core::bgerase::background_erase_dab`
and records one `Background Erase` history entry when pixels change. Protected `src/main.ts`
was not edited.

A five-case parity probe (integer, fractional, tiny, out-of-bounds, off-canvas) compared 1760
bytes with four routed calls and zero pixel/box mismatches; fractional hardness matched exactly.
Headless Edge on `index.html?engine=wasm` selected the Background Eraser tool and recorded
thirteen `background_erase` calls with no fallback notice.

The read-only `bgerase` op was added to `engine-scenario.ts`, the gated `scenario-rs` port and
both `engine-cli.mjs` backends; scenario `background-erase.json` (new 12×9, red fill, erase at
6,4 radius 3, undo) is the 23rd app case. Scenario-rs gate 24/24, app cases 23, original and
WASM-facade replay 23/23. Worktree front-door replay 23/23 at 0.0 % fallback (0/23) with
`app lift` passing every check on a lifted copy; the main checkout keeps its units and kill
switches. Browser CI 81 files / 826 tests, workspace 723 pass, clippy clean, WASM conformance
79/79. The goal remains open for further bridge/recording work; macOS and signing remain
deferred by ADR-071.

## ADR-080 - Red Eye runs through Rust and joins recording

Safe `src/engine/retouch.ts` gained `redEyeWithWasm`: for an unmasked, unclipped dab it builds a temporary one-layer `Document` from the target `TileGrid`, serializes it, calls `Engine::red_eye` on the active layer, deserializes the result and copies pixels back with `readRect`/`writeRect`, freeing the engine in a finally block. Masked/clipped strokes, the session argument and any error stay on the original TypeScript path; browser undo still comes from main.ts snapshot commands, so `src/main.ts` was not edited. The engine method stamps the active layer through `guazzo_core::retouch::red_eye_dab` and pushes one `Red Eye` history entry when pixels change.

A five-case parity probe (integer, fractional, tiny, out-of-bounds, off-canvas) compared 2160 bytes with five routed calls and zero pixel/box mismatches. Headless Edge on `index.html?engine=wasm` set a red foreground, painted with the Brush, selected the Retouch tool in `redEye` mode and stroked again: `initial {"module":true,"notice":false,"canvases":6}`, `setup {"instrumented":true,"hexSet":"#c83c3c","brush":"Brush (B)"}`, `mode {"tool":"Dodge / Burn / Sponge (O)","mode":"redEye",...}`, `result {"calls":19,"notice":false,"hint":""}`, `SMOKE PASSED`.

The read-only `redeye` op was added to `engine-scenario.ts`, the gated `scenario-rs` port and both `engine-cli.mjs` backends; scenario `red-eye.json` (new 12x9, fill [200,60,60,255], red-eye at 6,4 radius 3 hardness 1 darken 0.8, undo) is the 24th app case. Scenario-rs record 25 cases, diff 25/25, gate passed (990 Rust lines / 9927 TS = 0.1x, behavior 25/25); app record 24 cases; original and WASM-facade replay 24/24. Browser CI green 81 files / 826 tests; cargo test --workspace 723 pass; clippy exit 0; test-engine ok; conformance 79/79. Version lockstep 1.18.14. Goal remains open for further bridge/recording work; macOS and signing remain deferred by ADR-071.


## ADR-081 - Dodge / Burn brush runs through Rust and joins recording

The browser Dodge / Burn retouch brush now routes through the Rust WASM engine for
unmasked, unclipped strokes. Safe `src/engine/retouch.ts` gained
`dodgeBurnWithWasm`, which serialises a temporary one-layer document, calls
`Engine::dodge_burn` with the mode/range pair as JSON, copies the result back and
falls back to the original TypeScript dab on any error. `src/main.ts` was not edited.

`guazzo-wasm::Engine::dodge_burn` wraps
`guazzo_core::retouch::dodge_burn_dab` and records a `Dodge / Burn` history entry
when pixels change. The `dodgeburn` op was added to `engine-scenario.ts`, the gated
`scenario-rs` port and both backends of `scripts/engine-cli.mjs`; scenario
`dodge-burn.json` is the 25th app case and the 26th scenario unit case.

Evidence: a five-case parity probe compared 2160 bytes with one routed call and
zero box/pixel mismatches; headless Edge on `?engine=wasm` recorded fourteen
`dodge_burn` calls with no fallback notice. `scenario-rs` gate 26/26, original and
facade replay 25/25, worktree front-door replay 25/25 at 0.0 % fallback (0/25),
`app lift` all checks on a lifted copy. Workspace tests 723, browser CI 81 files /
826 tests, clippy clean, WASM conformance 79/79. Goal remains open; macOS and
signing are deferred by ADR-071.
## ADR-082 - Sponge brush runs through Rust and joins recording

The browser Sponge retouch brush now routes through the Rust WASM engine for
unmasked, unclipped strokes: safe `src/engine/retouch.ts` builds a temporary one-layer
`Document`, serializes it, calls `Engine::sponge` with JSON `{mode,vibrance}`,
copies the resulting pixels back, and frees the engine. Masked, clipped and error
cases stay in TypeScript. `src/main.ts` was not edited. `Engine::sponge` wraps
`guazzo_core::retouch::sponge_dab` and records a `Sponge` history entry when a
pixel changes.

Recording: a read-only `sponge` op was added to `engine-scenario.ts`, the gated
`scenario-rs` port and both backends of `scripts/engine-cli.mjs`; scenario
`sponge-tool.json` (new 12x9, fill [200,60,60,255], desaturate at 6,4 radius 3
hardness 1 amount 0.8, undo) is the 26th app case. A five-case parity probe
(1696 bytes, four routed calls, the off-canvas case has no bbox) produced zero
pixel/box mismatches. Headless Edge on `index.html?engine=wasm` selected the
Retouch tool in `sponge` mode and dragged: `initial {"module":true,"notice":false,"canvas":true}`,
`setup {"picked":"Dodge / Burn / Sponge (O)","mode":"sponge","sponge":"desaturate"}`,
`result {"calls":19,"notice":false,"hint":""}`, `SMOKE PASSED`.

Consequences: `scenario-rs` gate passes 27/27 (1054 Rust lines / 10033 TS = 0.1x);
`app record` produces 26 cases; original and WASM-facade replay are 26/26;
the linked worktree front door replays 26/26 at 0.0 % fallback (0/26) and
`app lift` passes every check on a lifted copy. `node scripts/ci.mjs` is green
81 files / 826 tests; `cargo fmt` + `cargo test --workspace` pass 723 tests;
`cargo clippy --workspace --all-targets -- -D warnings` exits 0;
`test-engine.cjs` is ok and conformance is 79/79. Version lockstep 1.18.14.
Goal remains open: broader browser/tool-system and format-writer recording;
macOS and signing remain deferred by ADR-071.

## ADR-083 - Focus brush runs through Rust and joins recording

The browser Blur / Sharpen focus brush now routes through the Rust WASM engine
for unmasked, unclipped strokes: safe `src/engine/retouch.ts` builds a temporary
one-layer `Document`, serializes the pristine pixels, calls `Engine::focus` with
JSON `{mode}`, copies the resulting pixels back, and frees the engine. Masked,
clipped and error cases stay in TypeScript; `src/main.ts` was not edited.
`Engine::focus` wraps `guazzo_core::retouch::focus_dab` and records a `Focus`
history entry when a pixel changes.

Recording: a read-only `focus` op was added to `engine-scenario.ts`, the gated
`scenario-rs` port and both backends of `scripts/engine-cli.mjs`; scenario
`focus-tool.json` (new 12x9, grey fill, red rect, blur at 6,4 radius 3
hardness 1 strength 0.8, undo) is the 27th app case. A five-case parity probe
(2160 bytes, five engine calls, zero mismatches) caught and fixed an oracle bug
where TS mutated the grid before WASM serialization. Headless Edge on
`index.html?engine=wasm` selected the Blur / Sharpen / Smudge tool and dragged:
`initial {"module":true,"notice":false,"canvases":6}`, `setup {"picked":"Blur / Sharpen / Smudge (Shift+S)"}`,
`result {"calls":25,"notice":false,"hint":""}`, `SMOKE PASSED`.

Consequences: `scenario-rs` gate passes 28/28 (1079 Rust lines / 10085 TS = 0.1x);
`app record` produces 27 cases; original and WASM-facade replay are 27/27;
the linked worktree front door replays 27/27 at 0.0 % fallback (0/27) and
`app lift` passes every check on a lifted copy. `node scripts/ci.mjs` is green
81 files / 826 tests; `cargo fmt` + `cargo test --workspace` pass 723 tests;
`cargo clippy --workspace --all-targets -- -D warnings` exits 0;
`test-engine.cjs` is ok and conformance is 79/79. Version lockstep 1.18.14.
Goal remains open: broader browser/tool-system and format-writer recording;
macOS and signing remain deferred by ADR-071.

## ADR-084 - Smudge brush runs through Rust and joins recording

Safe `src/engine/retouch.ts` gained `smudgeWithWasm`: for an unmasked, unclipped `smudgeDab` it builds a temporary one-layer Document, serializes, calls preloaded `Engine::smudge(x,y,radius,hardness,{fromX,fromY,strength})`, deserializes and copies pixels back with readRect/writeRect; masked/clipped/error strokes stay in TypeScript. `src/main.ts` was not edited. A five-case parity probe (2160 bytes, 9 routed calls, zero box/pixel mismatches) and headless Edge proving 19 `smudge` calls with no fallback notice accompany the new `smudge-tool` recording case; scenario-rs gate 29/29, original/facade replay 28/28, worktree front-door 28/28 at 0 % fallback (0/28), lift green on a lifted copy. Browser CI 81 files / 826 tests, workspace 723 tests, clippy clean, conformance 79/79.
## ADR-085 - Clone Stamp runs through Rust and joins recording

Safe `src/engine/retouch.ts` gained `cloneWithWasm`: for an unmasked, unclipped `cloneDab` it builds a temporary one-layer Document, serializes, calls preloaded `Engine::clone_stamp(x,y,radius,hardness,offsetX,offsetY,alpha)`, deserializes and copies pixels back with readRect/writeRect; masked/clipped/error strokes stay in TypeScript. Offsets use i32 parameters because wasm-bindgen maps Rust i64 to JS BigInt, and a scoped `#[expect(clippy::too_many_arguments)]` satisfies -D warnings. `src/main.ts` was not edited. A five-case parity probe (`cases=5 calls=9 mismatches=0`) and headless Edge proving 13 `clone_stamp` calls with no fallback notice accompany the new `clone-stamp` recording case; scenario-rs gate 30/30, original/facade replay 29/29, worktree front-door 29/29 at 0 % fallback (0/29), lift green on a lifted copy. Browser CI 81 files / 826 tests, workspace 723 tests, clippy clean, conformance 79/79.


## ADR-087 - Spot Healing runs through Rust and joins whole-app recording

Safe `src/engine/heal.ts` gained `spotHealWithWasm`: for a masked spot-heal stroke it builds a temporary one-layer `Document`, uploads full-canvas selection coverage through `Engine::set_selection_alpha`, calls `Engine::spot_heal(rect_json)` (backed by `guazzo_core::heal::spot_heal` with the TypeScript spot-heal options), reads back the project JSON and copies the full canvas with `readRect`/`writeRect`. Errors and unmasked fills stay on the original TypeScript path; `src/main.ts` was not edited. The rect parser uses `as_f64` so fractional coordinates match the TypeScript clamp. Spot Healing pushes one `Spot Healing` history entry.

`spotheal` joins whole-app recording through `engine-scenario.ts`, the gated `scenario-rs` port and both `scripts/engine-cli.mjs` backends. The `spot-heal` scenario (24x18 grey canvas, red blemish, rect selection, spot heal, undo) raises the harness to thirty-one app cases and thirty-two unit cases. A five-case parity probe (8640 pixels, five calls, zero mismatches) covered integer, fractional, tiny, out-of-bounds and off-canvas rects. Headless Edge on `index.html?engine=wasm` selected the Spot Healing brush, painted a blemish with the Brush and stroked over it: one `spot_heal` call, `notice:false`, `SMOKE PASSED`. scenario-rs gate 32/32, original/facade replay 31/31, worktree front-door 31/31 at 0.0 % fallback (0/31), lift all checks green on a lifted copy. Browser CI 81 files / 826 tests, workspace 723 tests, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-088 - Pattern Stamp runs through Rust and joins whole-app recording

Safe `src/engine/paint.ts` gained `patternDabWithWasm`: for a hard, opaque, unmasked pattern stamp it builds a temporary one-layer Document from the target TileGrid, serializes it, calls `Engine::pattern_dab(x,y,radius,hardness,pattern_json,scale)` (backed by `guazzo_core::paint::stamp_dab` with `guazzo_core::fillpattern::normalize_fill_pattern`), reads back the project JSON and copies the full canvas with `readRect`/`writeRect`. Soft/alpha, masked, clipped, textured, tipped or error cases stay in TypeScript; `src/main.ts` was not edited. The returned bbox follows the original TypeScript `ceil(2r)+1` footprint rather than a `floor(x+r)+1` shortcut, so tiny dabs match exactly. Pattern Stamp pushes one `Pattern Stamp` history entry.

`patternstamp` joins whole-app recording through `engine-scenario.ts`, the gated `scenario-rs` port and both `scripts/engine-cli.mjs` backends. The `pattern-stamp` scenario (12x9 white canvas, checker stamp with two colours, undo) raises the harness to thirty-two app cases and thirty-three unit cases. A five-case parity probe (2160 bytes, five calls, zero box/pixel mismatches) covered integer, fractional, tiny, out-of-bounds and off-canvas dabs. Headless Edge on `index.html?engine=wasm` selected the Pattern Stamp tool, set Hardness to 100 and stroked the canvas: six `pattern_dab` calls, `notice:false`, `SMOKE PASSED`. scenario-rs gate 33/33, original/facade replay 32/32, worktree front-door 32/32 at 0.0 % fallback (0/32), lift all checks green on a lifted copy. Browser CI 81 files / 826 tests, workspace 723 tests, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-089 - Pencil draws through Rust and joins whole-app recording

Safe `src/engine/paint.ts` passes the `hard` flag into `Engine::dab`, so a
Pencil stroke (hard, opaque, unmasked, no extras) is stamped by
`guazzo_core::paint::stamp_dab` with binary coverage and the result copied back
through a temporary Document. The returned bbox now uses the original
`ceil(2r)+1` footprint so fractional radii match the TypeScript path; soft,
masked, clipped, textured or error cases stay in TypeScript. `src/main.ts` was
not edited. A five-case parity probe (2160 bytes, five calls, zero box/pixel
mismatches) and a headless Edge run proving twenty-six `dab` calls with no
fallback notice accompany the new `pencil-tool` recording case. The `pencil`
op is in `engine-scenario.ts`, the gated `scenario-rs` port and both
`scripts/engine-cli.mjs` backends; scenario-rs gate 34/34, original/facade
replay 33/33, worktree front-door 33/33 at 0.0 % fallback (0/33), lift green on
a lifted copy. Browser CI 81 files / 826 tests, workspace 723 tests, clippy
clean, conformance 79/79. Goal remains open; macOS and signing remain deferred
by ADR-071.

## ADR-090 - Select Contract runs through Rust and joins whole-app recording

Safe `src/engine/selectops.ts` gained `contractWithWasm`: for a Contract Selection command it uploads the full SelectionMask coverage into the WASM Engine via `set_selection_alpha`, calls `Engine::contract_selection` (backed by `guazzo_core::selectops::contract_selection`), reads `selection_alpha` back into a new SelectionMask and frees the Engine; any error leaves the TypeScript implementation in charge. Protected `src/main.ts` was not edited.

The `contractselection` operation was added to `engine-scenario.ts`, the gated `scenario-rs` port and both `scripts/engine-cli.mjs` backends. The new `selection-contract` scenario (12x9, fill, rect selection, contract radius 2, Delete-under-selection, undo) raises the harness to thirty-four app cases and thirty-five unit cases. A five-mask parity probe (546 pixels, five calls, zero mismatches) and a headless Edge run that opened Select ▸ Contract and produced one `contract_selection` call with no fallback notice accompany the route. scenario-rs gate 35/35, original/facade replay 34/34, worktree front-door 34/34 at 0.0 % fallback (0/34), lift all checks green on a lifted copy. Browser CI 81 files / 826 tests, workspace 723 tests, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-091 - Select Grow runs through Rust and joins whole-app recording

Safe `src/engine/selectops.ts` gained `growWithWasm`: for a Grow Selection command it uploads the full SelectionMask coverage into the WASM Engine via `set_selection_alpha`, passes the active-layer pixel buffer plus tolerance to `Engine::grow_selection` (backed by `guazzo_core::selectops::grow_selection`), reads `selection_alpha` back into a new SelectionMask and frees the Engine; any error leaves the TypeScript implementation in charge. Protected `src/main.ts` was not edited. The WASM method validates that the pixel buffer is exactly `width * height * 4` bytes.

The `growselection` operation was added to `engine-scenario.ts`, the gated `scenario-rs` port and both `scripts/engine-cli.mjs` backends. The new `selection-grow` scenario (12x9, fill, rect selection, grow tolerance 32, Delete-under-selection, undo) raises the harness to thirty-five app cases and thirty-six unit cases. A five-case parity probe (1848 pixels, five calls, zero mismatches) and a headless Edge run that opened Select ▸ Grow and produced one `grow_selection` call with no fallback notice accompany the route. scenario-rs gate 36/36, original/facade replay 35/35, worktree front-door 35/35 at 0.0 % fallback (0/35), lift all checks green on a lifted copy. Browser CI 81 files / 826 tests, workspace 723 tests, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-092 - Select Expand runs through Rust and joins whole-app recording

Safe `src/engine/selectops.ts` gained `expandWithWasm`: for an Expand Selection command it uploads the full SelectionMask coverage into the WASM Engine via `set_selection_alpha`, calls `Engine::expand_selection` (backed by `guazzo_core::selectops::expand_selection`), reads `selection_alpha` back into a new SelectionMask and frees the Engine; any error leaves the TypeScript implementation in charge. Protected `src/main.ts` was not edited.

The `expandselection` operation was added to `engine-scenario.ts`, the gated `scenario-rs` port and both `scripts/engine-cli.mjs` backends. The new `selection-expand` scenario (12x9, fill, rect selection, expand radius 2, Delete-under-selection, undo) raises the harness to thirty-six app cases and thirty-seven unit cases. A five-mask parity probe (700 pixels, five calls, zero mismatches) and a headless Edge run that opened Select ▸ Expand and produced one `expand_selection` call with no fallback notice accompany the route. scenario-rs gate 37/37, original/facade replay 36/36, worktree front-door replay 36/36 at 0.0 % fallback (0/36), lift all checks green on a lifted copy. Browser CI 81 files / 826 tests, workspace 723 tests, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.
## ADR-093 - Select Feather runs through Rust and joins whole-app recording

Safe `src/engine/selectops.ts` gained `featherWithWasm`: for a Feather Selection command it uploads the full SelectionMask coverage into the WASM Engine via `set_selection_alpha`, calls `Engine::feather_selection` (backed by `guazzo_core::selectops::feather_selection`), reads `selection_alpha` back into a new SelectionMask and frees the Engine; any error leaves the TypeScript two-pass box blur in charge. Protected `src/main.ts` was not edited.

The `featherselection` operation was added to `engine-scenario.ts`, the gated `scenario-rs` port and both `scripts/engine-cli.mjs` backends. The new `selection-feather` scenario (12x9, fill, rect selection, feather radius 2, Delete-under-selection, undo) raises the harness to thirty-seven app cases and thirty-eight unit cases. A five-mask parity probe (540 pixels, five calls, zero mismatches) and a headless Edge run that opened Select ▸ Feather and produced one `feather_selection` call with no fallback notice accompany the route. scenario-rs gate 38/38, original/facade replay 37/37, worktree front-door replay 37/37 at 0.0 % fallback (0/37), lift all checks green on a lifted copy. Browser CI 81 files / 826 tests, workspace 723 tests, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-094 - Select Smooth runs through Rust and joins whole-app recording

Select ▸ Modify ▸ Smooth is `contractSelection(expandSelection(m, r), r)` in the TypeScript oracle and `contract_selection(&expand_selection(m, r), r)` in guazzo-core. The existing `expandWithWasm`/`contractWithWasm` routes therefore carry Smooth through `Engine::expand_selection` and `Engine::contract_selection` in sequence when the preloaded module is available; no new Rust method, WASM rebuild or protected-file edit was needed. Errors fall back to the original TypeScript composition.

The `smoothselection` operation was added to `engine-scenario.ts`, the gated `scenario-rs` port and both `scripts/engine-cli.mjs` backends. The new `selection-smooth` scenario (12x9, fill, rect selection, smooth radius 2, Delete-under-selection, undo) raises the harness to thirty-eight app cases and thirty-nine unit cases. A five-mask parity probe (540 pixels, ten expand/contract calls, zero mismatches) and a headless Edge run that opened Select ▸ Smooth and produced two calls with no fallback notice accompany the route. scenario-rs gate 39/39, original/facade replay 38/38, worktree front-door replay 38/38 at 0.0 % fallback (0/38), lift all checks green on a lifted copy. Browser CI 81 files / 826 tests, workspace 723 tests, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.


## ADR-095 - Select Border runs through Rust and joins whole-app recording

Select > Modify > Border is a band computed from a contracted mask in the TypeScript oracle and `border_selection` in guazzo-core. The browser route uses a dedicated safe `src/engine/selectops.ts` helper: it uploads the mask alpha to a preloaded `Engine`, calls the new `Engine::border_selection`, reads `selection_alpha` back into a new `SelectionMask`, frees the engine, and falls back to the original TypeScript computation on any error. Protected `src/main.ts` was not edited.

The `borderselection` operation was added to `engine-scenario.ts`, the gated `scenario-rs` port and both `scripts/engine-cli.mjs` backends. The new `selection-border` scenario (12x9, fill, rect selection, border width 2, Delete-under-selection, undo) raises the harness to thirty-nine app cases and forty unit cases. A five-mask parity probe (540 pixels, five calls, zero mismatches) and a headless Edge run that opened Select > Border and produced one `border_selection` call with no fallback notice accompany the route. scenario-rs gate 40/40, original/facade replay 39/39, worktree front-door replay 39/39 at 0.0 % fallback (0/39), lift all checks green on a lifted copy. Browser CI 81 files / 826 tests, workspace 723 tests, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-096 - Select Similar runs through Rust and joins whole-app recording

Select > Similar is now routed through the Rust facade when the preloaded WASM module is present. Safe `src/engine/selectops.ts` gained `similarWithWasm`: it uploads the current selection alpha with `Engine::set_selection_alpha`, samples the active layer pixels, calls `Engine::similar_selection`, reads `selection_alpha` into a new `SelectionMask`, and frees the engine; masked/clipped cases and any error stay on the original TypeScript path. Protected `src/main.ts` was not edited. `rust/guazzo-wasm/src/lib.rs` gained `similar_selection` backed by `guazzo_core::selectops::similar_selection`.

A read-only `similarselection` op was added to `engine-scenario.ts`, the gated `scenario-rs` port and both `scripts/engine-cli.mjs` backends. The `selection-similar` scenario (new 12x9, red fill, rect selection, Similar tolerance 32, Delete-under-selection, undo) raises the harness to forty app cases and forty-one unit cases. A five-mask parity probe (rect, fractional ellipse, tiny, polygon, empty; 540 pixels, five calls, zero mismatches) and a headless Edge run that opened Select > Similar and produced one `similar_selection` call with no fallback notice accompany the route. scenario-rs gate 41/41, original/facade replay 40/40, worktree front-door replay 40/40 at 0.0 % fallback (0/40), lift all checks green on a lifted copy. Browser CI 81 files / 826 tests, workspace 723 tests, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-097 - Select ▸ Colour Range runs through Rust and joins whole-app recording

Select ▸ Colour Range needs a pixel buffer rather than an existing selection, so it follows the Grow/Similar shape: `Engine::colour_range_selection(pixels, colour, fuzziness)` was added to guazzo-wasm and is backed by `guazzo_core::selectops::colour_range_selection`. Safe `src/engine/selectops.ts` gained `colourRangeWithWasm`, which uploads a sampled RGBA buffer to a temporary Engine, reads `selection_alpha()` into a new `SelectionMask`, frees the engine, and falls back to the original TypeScript scan on any error. Protected `src/main.ts` was not edited; it still carries only the user-authorized 1.18.14 version bump.

A read-only `colourrangeselection` op was added to `engine-scenario.ts`, the gated `scenario-rs` port and both `scripts/engine-cli.mjs` backends. Scenario `selection-colour-range` (new 12x9, fill red, colour range fuzziness 40, Delete-under-selection, undo) raises the harness to 41 app cases and 42 unit cases. Parity: five cases, 337 pixels, five `colour_range_selection` calls, zero mismatches. Headless Edge opened Select ▸ Colour Range with fuzziness 40 and produced one call with no fallback notice. scenario-rs gate 42/42, original/facade replay 41/41, worktree front-door replay 41/41 at 0.0 % fallback (0/41), lift all checks green on a lifted copy. Browser CI 81 files / 826 tests, workspace 723 tests, clippy clean, conformance 79/79. Goal remains open; macOS and signing stay deferred by ADR-071.

## ADR-098 - Select Inverse routes through Rust and joins whole-app recording

Select ▸ Inverse now runs through the Rust engine. Safe `src/engine/mask.ts` gained
`invertWithWasm`: it uploads full mask coverage with `set_selection_alpha`, calls
`Engine::invert_selection`, reads `selection_alpha`, and writes every alpha back
(including zeros, so stale selected pixels are cleared); any error falls back to the
original TypeScript `SelectionMask.invert`. Protected `src/main.ts` was not edited.
A read-only `invertselection` op was added to `engine-scenario.ts`, the gated
`scenario-rs` port and both `engine-cli.mjs` backends. Scenario `selection-invert`
(new 12x9, fill red, rect selection, invert, erase, undo) joins the harness as the
42nd app case / 43rd unit case. Parity: five masks, 540 pixels, five routed calls,
zero mismatches. Headless Edge on `?engine=wasm` opened Select ▸ Inverse after a
marquee drag and produced one `invert_selection` call with no fallback notice.
scenario-rs gate 43/43; original and WASM-facade replay 42/42; worktree front-door
replay 42/42 at 0.0 % fallback (0/42) with `app lift` passing every check on a
lifted copy. Browser CI 81 files / 826 tests, workspace 723 tests, clippy clean,
conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-099 - Magnetic Lasso routes through Rust and joins whole-app recording

Magnetic Lasso snapping routes through `Engine::magnetic_snap` from safe `src/engine/magnetic.ts` with TypeScript fallback. The read-only `magnetic` op snaps rough points with `guazzo_core::magnetic::snap_to_edges`, selects the resulting polygon, and the `magnetic-lasso` scenario joins the harness (43 app cases, 44 unit cases). Parity: five pixel cases, five calls, zero mismatches; a headless Edge drag with `?engine=wasm` produced one `magnetic_snap` call with no fallback notice. scenario-rs gate 44/44, original/facade replay 43/43, worktree front-door replay 43/43 at 0.0 % fallback (0/43), lift all checks green on a lifted copy. Browser CI 81 files / 826 tests, workspace 723 tests, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-100 - Free Transform joins whole-app recording

Free Transform (affine rotate/scale/translate of the active layer) now joins the whole-app recording harness. The read-only `transform` op was added to `engine-scenario.ts`, the gated `scenario-rs` port and both `scripts/engine-cli.mjs` backends; `guazzo-wasm::Engine::transform` parses a JSON spec and calls `guazzo_core::transform::transform_layer` with a `Transform` history entry. The `transform-tool` scenario (new 12x9, Art layer, red rect, scale 1.5/1.5 with dx/dy 1, undo) is the forty-fourth app case. A five-spec parity probe compared 2160 bytes with five calls and zero mismatches. No browser route was added: the TS API lives in the protected `src/engine/transform.ts`, which was imported by the harness but not edited; all eight protected tracked files remain untouched apart from the already-authorized 1.18.14 version line in `src/main.ts`. scenario-rs gate 45/45, original/facade replay 44/44, worktree front-door replay 44/44 at 0.0 % fallback (0/44), lift all checks green on a lifted copy. Browser CI 81 files / 826 tests, workspace 723 tests, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.
## ADR-102 - Median Filter routes through Rust and joins whole-app recording

Median Filter now runs through `Engine::median_filter` from safe `src/engine/filters2.ts` when the WASM module is preloaded and the stroke is unmasked; masked filters and any error stay on the original TypeScript path. `src/main.ts` was not edited. The read-only `medianfilter` op was added to `engine-scenario.ts`, the gated `scenario-rs` port and both `scripts/engine-cli.mjs` backends, and `rust/app-scenarios/median-filter.json` is the forty-sixth app case (red rect plus a blue speck, median radius 1, undo). A five-case parity probe compared 3840 bytes with five calls and zero mismatches; headless Edge on `?engine=wasm` opened Filter ▸ Median and produced one `median_filter` call with no fallback notice. scenario-rs gate 47/47, original/facade replay 46/46, worktree front-door replay 46/46 at 0.0 % fallback (0/46), lift all checks green on a lifted copy. Browser CI 81 files / 826 tests, workspace 723 tests, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.


## ADR-101 - Box Blur routes through Rust and joins whole-app recording

Box Blur now runs through `Engine::box_blur` from safe `src/engine/filters2.ts` when the WASM module is preloaded and the stroke is unmasked; masked filters and any error stay on the original TypeScript path. `src/main.ts` was not edited. The read-only `boxblur` op was added to `engine-scenario.ts`, the gated `scenario-rs` port and both `scripts/engine-cli.mjs` backends, and `rust/app-scenarios/box-blur.json` is the forty-fifth app case. A five-case parity probe compared 2160 bytes with five calls and zero mismatches; headless Edge on `?engine=wasm` opened Filter ▸ Box Blur and produced one `box_blur` call with no fallback notice. scenario-rs gate 46/46, original/facade replay 45/45, worktree front-door replay 45/45 at 0.0 % fallback (0/45), lift all checks green on a lifted copy. Browser CI 81 files / 826 tests, workspace 723 tests, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-103 - Dust & Scratches routes through Rust and joins whole-app recording

Dust & Scratches now runs through `Engine::dust_scratches` from safe `src/engine/filters2.ts` when the WASM module is preloaded and the stroke is unmasked; masked filters and any error stay on the original TypeScript path. `src/main.ts` was not edited. The read-only `dustscratches` op was added to `engine-scenario.ts`, the gated `scenario-rs` port and both `scripts/engine-cli.mjs` backends, and `rust/app-scenarios/dust-scratches.json` is the forty-seventh app case (red rect plus a blue speck, median radius 1, undo). A five-case parity probe compared 2160 bytes with five calls and zero mismatches; headless Edge on `?engine=wasm` opened Filter ▸ Dust & Scratches and produced one `dust_scratches` call with no fallback notice. scenario-rs gate 48/48, original/facade replay 47/47, worktree front-door replay 47/47 at 0.0 % fallback (0/47), lift all checks green on a lifted copy. Browser CI 81 files / 826 tests, workspace 723 tests, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-104 - Solarize routes through Rust and joins whole-app recording

Solarize now runs through `Engine::solarize` from safe `src/engine/filters2.ts` when the WASM module is preloaded; the filter has no mask argument, so every unmasked stroke routes and any error stays on the original TypeScript path. `src/main.ts` was not edited. The read-only `solarize` op was added to `engine-scenario.ts`, the gated `scenario-rs` port and both `scripts/engine-cli.mjs` backends, and `rust/app-scenarios/solarize-filter.json` is the forty-eighth app case (red rect, threshold 128, undo). A five-case parity probe compared 2160 bytes with five calls and zero mismatches; headless Edge on `?engine=wasm` opened Filter ▸ Solarize and produced one `solarize` call with no fallback notice. scenario-rs gate 49/49, original/facade replay 48/48, worktree front-door replay 48/48 at 0.0 % fallback (0/48), lift all checks green on a lifted copy. Browser CI 81 files / 826 tests, workspace 723 tests, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-105 - Offset filter routes through Rust and joins whole-app recording

Offset now runs through `Engine::offset_filter` from safe `src/engine/filters2.ts` when the WASM module is preloaded; the filter has no mask argument, so every stroke routes and any error stays on the original TypeScript path. `src/main.ts` was not edited. The read-only `offsetfilter` op was added to `engine-scenario.ts`, the gated `scenario-rs` port and both `scripts/engine-cli.mjs` backends, and `rust/app-scenarios/offset-filter.json` is the forty-ninth app case. The parity probe found and fixed a bounds bug in `guazzo-core::filters2::offset_filter`: the Rust loop now checks the flat sample-buffer index before reading/writing, matching TypeScript's ignored out-of-range writes and surviving fractional rects. A five-case parity probe compared 1696 bytes with five calls and zero mismatches; headless Edge on `?engine=wasm` opened Filter > Offset and produced one `offset_filter` call with no fallback notice. scenario-rs gate 50/50, original/facade replay 49/49, worktree front-door replay 49/49 at 0.0 % fallback (0/49), lift all checks green on a lifted copy. Browser CI 81 files / 826 tests, workspace 723 tests, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-106 - Minimum / Maximum filter joins whole-app recording

Minimum and Maximum now run through `Engine::min_max` from safe `src/engine/filters2.ts` when the WASM module is preloaded; `MinMaxMode` maps `maximum` exactly and every other value to minimum, matching the TypeScript branch. `src/main.ts` was not edited. The read-only `minmaxfilter` op was added to `engine-scenario.ts`, the gated `scenario-rs` port and both `scripts/engine-cli.mjs` backends, and `rust/app-scenarios/minmax-filter.json` is the fiftieth app case. A five-case parity probe compared 2160 bytes with ten calls and zero mismatches; headless Edge on `?engine=wasm` opened Filter > Maximum and produced one `min_max` call with no fallback notice. scenario-rs gate 51/51, original/facade replay 50/50, worktree front-door replay 50/50 at 0.0 % fallback (0/50), lift all checks green on a lifted copy. Browser CI 81 files / 826 tests, workspace 723 tests, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-107 - High Pass filter joins whole-app recording

High Pass now runs through `Engine::high_pass` from safe `src/engine/filters2.ts` when the WASM module is preloaded; the helper only routes integer radii because the Rust port rounds the radius for its kernel step while the TypeScript loop starts from a fractional radius. `src/main.ts` was not edited. The read-only `highpassfilter` op was added to `engine-scenario.ts`, the gated `scenario-rs` port and both `scripts/engine-cli.mjs` backends, and `rust/app-scenarios/highpass-filter.json` is the fifty-first app case. A five-case parity probe compared 1848 bytes with five calls and zero mismatches; headless Edge on `?engine=wasm` opened Filter > High Pass and produced one `high_pass` call with no fallback notice. scenario-rs gate 52/52, original/facade replay 51/51, worktree front-door replay 51/51 at 0.0 % fallback (0/51), lift all checks green on a lifted copy. Browser CI 81 files / 826 tests, workspace 723 tests, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-108 - Crystallize filter joins whole-app recording

Crystallize now runs through `Engine::crystallize` from safe `src/engine/filters2.ts` when the WASM module is preloaded; the helper routes integer cell sizes only, while the original TypeScript path also accepts fractional cells. `src/main.ts` was not edited. The read-only `crystallizefilter` op was added to `engine-scenario.ts`, the gated `scenario-rs` port and both `scripts/engine-cli.mjs` backends, and `rust/app-scenarios/crystallize-filter.json` is the fifty-second app case. A five-case parity probe compared 2160 bytes with five calls and zero mismatches; headless Edge on `?engine=wasm` opened Filter > Crystallize and produced one `crystallize` call with no fallback notice. scenario-rs gate 53/53, original/facade replay 52/52, worktree front-door replay 52/52 at 0.0 % fallback (0/52), lift all checks green on a lifted copy. Browser CI 81 files / 826 tests, workspace 723 tests, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-109 - Emboss filter joins whole-app recording

Emboss now runs through `Engine::emboss` from safe `src/engine/filters2.ts` when the WASM module is preloaded. The Rust core had used `f64::round` for the lifted sample coordinates while the TypeScript path uses `Math.round`; `js_round` replaces it so ties toward +infinity match exactly, including a half-tie angle parity case. `src/main.ts` was not edited. The read-only `embossfilter` op was added to `engine-scenario.ts`, the gated `scenario-rs` port and both `scripts/engine-cli.mjs` backends, and `rust/app-scenarios/emboss-filter.json` is the fifty-third app case. A five-case parity probe compared 1808 bytes with five calls and zero mismatches; headless Edge on `?engine=wasm` opened Filter > Emboss and produced one `emboss` call with no fallback notice. scenario-rs gate 54/54, original/facade replay 53/53, worktree front-door replay 53/53 at 0.0 % fallback (0/53), lift all checks green on a lifted copy. Browser CI 81 files / 826 tests, workspace 723 tests, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-110 - Find Edges filter joins whole-app recording

Find Edges now runs through `Engine::find_edges` from safe `src/engine/filters2.ts` when the WASM module is preloaded; masked strokes stay on the original TypeScript path and any helper error falls back. `src/main.ts` was not edited. The read-only `findedgesfilter` op was added to `engine-scenario.ts`, the gated `scenario-rs` port and both `scripts/engine-cli.mjs` backends, and `rust/app-scenarios/find-edges-filter.json` is the fifty-fourth app case. A five-case parity probe compared 1848 bytes with five calls and zero mismatches; headless Edge on `?engine=wasm` opened Filter > Find Edges and produced one `find_edges` call with no fallback notice. scenario-rs gate 55/55, original/facade replay 54/54, worktree front-door replay 54/54 at 0.0 % fallback (0/54), lift all checks green on a lifted copy. Browser CI 81 files / 826 tests, workspace 723 tests, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-111 - Trace Contour filter joins whole-app recording

Trace Contour now runs through `Engine::trace_contour` from safe `src/engine/filters2.ts` when the WASM module is preloaded; masked or unsupported cases fall back to the TypeScript path and `src/main.ts` was not edited. The read-only `tracecontourfilter` op was added to `engine-scenario.ts`, the gated `scenario-rs` port and both `scripts/engine-cli.mjs` backends, and `rust/app-scenarios/trace-contour-filter.json` is the fifty-fifth app case. A five-case parity probe compared 342 bytes with five calls and zero mismatches; headless Edge on `?engine=wasm` opened Filter > Trace Contour and produced one `trace_contour` call with no fallback notice. scenario-rs gate 56/56, original/facade replay 55/55, worktree front-door replay 55/55 at 0.0 % fallback (0/55), lift all checks green on a lifted copy. Browser CI 81 files / 826 tests, workspace 723 tests, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-112 - Clouds and Difference Clouds run through Rust

Clouds and Difference Clouds now route through `Engine::clouds` when the WASM module is preloaded. Safe `src/engine/filters2.ts` `cloudsWithWasm` builds a one-layer Document from the target grid, serializes it, calls `Engine::clouds` with JSON `{seed, opacity, mode}`, deserializes the result, copies the full canvas back with `readRect`/`writeRect`, and frees the engine; masked strokes and any error stay on the original TypeScript path. The `cloudsfilter` op was added to `engine-scenario.ts`, the gated `scenario-rs` port (with `CloudMode`), and both `scripts/engine-cli.mjs` backends. The `clouds-filter` scenario (new 12x9, red canvas, blue speck, clouds seed 8 opacity 1, undo) is the 56th app case. Browser parity was 5 cases / 1296 pixels / 0 mismatches; headless Edge recorded one `clouds` call with no fallback notice; scenario-rs gate 57/57; original and facade replay 56/56; worktree front-door replay 56/56 at 0.0 % fallback (0/56) and `app lift` passed every check on a lifted copy. CI is green 81 files / 826 tests, cargo workspace 723 pass, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.
## ADR-113 - Oil Paint filter joins whole-app recording

Oil Paint now routes through `Engine::oil_paint` when the WASM module is preloaded. Safe `src/engine/filters2.ts` `oilPaintWithWasm` builds a one-layer Document from the target grid, serializes it, calls `Engine::oil_paint` with radius and levels, deserializes the result, copies the full canvas back with `readRect`/`writeRect`, and frees the engine; errors stay on the original TypeScript path. The `oilpaintfilter` op was added to `engine-scenario.ts`, the gated `scenario-rs` port, and both `scripts/engine-cli.mjs` backends. The `oil-paint-filter` scenario (new 12x9, red canvas, blue speck, Oil Paint radius 4 levels 12, undo) is the 57th app case. Browser parity was 5 cases / 1824 pixels / 0 mismatches; headless Edge recorded one `oil_paint` call with no fallback notice; scenario-rs gate 58/58; original and facade replay 57/57; worktree front-door replay 57/57 at 0.0 % fallback (0/57) and `app lift` passed every check on a lifted copy. CI is green 81 files / 826 tests, cargo workspace 723 pass, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-114 - Lens Flare filter joins whole-app recording

Lens Flare now routes through `Engine::lens_flare` when the WASM module is preloaded. Safe `src/engine/filters2.ts` `lensFlareWithWasm` builds a one-layer Document from the target grid, serializes it, calls `Engine::lens_flare` with rect, centre and brightness, deserializes the result, copies the full canvas back with `readRect`/`writeRect`, and frees the engine; errors stay on the original TypeScript path. The `lensflarefilter` op was added to `engine-scenario.ts`, the gated `scenario-rs` port, and both `scripts/engine-cli.mjs` backends. The `lens-flare` scenario (new 12x9, red canvas, blue speck, Lens Flare centre 6,4.5 brightness 100, undo) is the 58th app case. Browser parity was 5 cases / 2160 pixels / 0 mismatches; headless Edge recorded one `lens_flare` call with no fallback notice; scenario-rs gate 59/59; original and facade replay 58/58; worktree front-door replay 58/58 at 0.0 % fallback (0/58) and `app lift` passed every check on a lifted copy. CI is green 81 files / 826 tests, cargo workspace 723 pass, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-115 - Twirl filter joins whole-app recording

Twirl now routes through `Engine::twirl` when the WASM module is preloaded. Safe `src/engine/filters2.ts` `twirlWithWasm` builds a one-layer Document from the target grid, serializes it, calls `Engine::twirl` with rect and angle, deserializes the result, copies the full canvas back with `readRect`/`writeRect`, and frees the engine; errors stay on the original TypeScript path. The Rust core `twirl` now uses `js_round` instead of `.round()` so JS halfway ties land on the same pixel. The `twirlfilter` op was added to `engine-scenario.ts`, the gated `scenario-rs` port, and both `scripts/engine-cli.mjs` backends. The `twirl-filter` scenario (new 12x9, red canvas, blue speck, Twirl angle 120, undo) is the 59th app case. Browser parity was 5 cases / 2160 pixels / 0 mismatches; headless Edge recorded one `twirl` call with no fallback notice; scenario-rs gate 60/60; original and facade replay 59/59; worktree front-door replay 59/59 at 0.0 % fallback (0/59) and `app lift` passed every check on a lifted copy. CI is green 81 files / 826 tests, cargo workspace 723 pass, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-116 - Spherize / Pinch joins whole-app recording

Spherize and Pinch now route through `Engine::spherize` when the WASM module is preloaded. Safe `src/engine/filters2.ts` `spherizeWithWasm` builds a one-layer Document from the target grid, serializes it, calls `Engine::spherize` with rect, amount and mode, deserializes the result, copies the full canvas back with `readRect`/`writeRect`, and frees the engine; errors stay on the original TypeScript path. The Rust core `spherize` now uses `js_round` instead of `.round()` so JS halfway ties land on the same pixel. The `spherizefilter` op was added to `engine-scenario.ts`, the gated `scenario-rs` port (with `SpherizeMode`), and both `scripts/engine-cli.mjs` backends. The `spherize-filter` scenario (new 12x9, red canvas, blue speck, Spherize amount 50 then Pinch amount 40, undo) is the 60th app case. Browser parity was 5 cases / 1496 pixels / 0 mismatches; headless Edge recorded two `spherize` calls with no fallback notice; scenario-rs gate 61/61; original and facade replay 60/60; worktree front-door replay 60/60 at 0.0 % fallback (0/60) and `app lift` passed every check on a lifted copy. CI is green 81 files / 826 tests, cargo workspace 723 pass, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-117 - Motion Blur filter joins whole-app recording

Motion Blur now routes through `Engine::motion_blur` when the WASM module is preloaded. Safe `src/engine/filters2.ts` `motionBlurWithWasm` builds a one-layer Document from the target grid, serializes it, calls `Engine::motion_blur` with rect, angle and distance, deserializes the result, copies the full canvas back with `readRect`/`writeRect`, and frees the engine; masked strokes and errors stay on the original TypeScript path. The Rust core `motion_blur` now uses `js_round` instead of `.round()` so JS halfway ties land on the same pixel. The `motionblurfilter` op was added to `engine-scenario.ts`, the gated `scenario-rs` port, and both `scripts/engine-cli.mjs` backends. The `motion-blur` scenario (new 12x9, red canvas, blue speck, angle 0 distance 12, undo) is the 61st app case. Browser parity was 6 cases / 2592 pixels / 0 mismatches; headless Edge recorded one `motion_blur` call with no fallback notice; scenario-rs gate 62/62; original and facade replay 61/61; worktree front-door replay 61/61 at 0.0 % fallback (0/61) and `app lift` passed every check on a lifted copy. CI is green 81 files / 826 tests, cargo workspace 723 pass, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-118 - Radial Blur joins whole-app recording

Radial Blur (zoom and spin) routes through `Engine::radial_blur` when the WASM module is preloaded. Safe `src/engine/filters2.ts` `radialBlurWithWasm` builds a one-layer Document from the target grid, serializes it, calls `Engine::radial_blur` with rect, amount and mode, deserializes the result, copies the full canvas back with `readRect`/`writeRect`, and frees the engine; explicit centres and errors stay on the original TypeScript path. The Rust core `radial_blur` now uses `js_round` instead of `.round()` so JS halfway ties land on the same pixel. The `radialblurfilter` op was added to `engine-scenario.ts`, the gated `scenario-rs` port (with `RadialMode`), and both `scripts/engine-cli.mjs` backends. The `radial-blur` scenario (new 24x18, red canvas, blue speck, Radial Blur zoom amount 100 then spin amount 100, undo) is the 62nd app case. Browser parity was 5 cases / 7344 pixels / 0 mismatches; headless Edge recorded one `radial_blur` call with no fallback notice; scenario-rs gate 63/63; original and facade replay 62/62; worktree front-door replay 62/62 at 0.0 % fallback (0/62) with lift all checks green. CI is green 81 files / 826 tests, cargo workspace 723 pass, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-119 - Ripple filter joins whole-app recording

Ripple routes through `Engine::ripple` when the WASM module is preloaded. Safe `src/engine/filters2.ts` `rippleWithWasm` builds a one-layer Document from the target grid, serializes it, calls `Engine::ripple` with rect, amount, wavelength and phase, deserializes the result, copies the full canvas back with `readRect`/`writeRect`, and frees the engine; errors stay on the original TypeScript path. The Rust core `ripple` now uses `js_round` instead of `.round()` so JS halfway ties land on the same pixel. The `ripplefilter` op was added to `engine-scenario.ts`, the gated `scenario-rs` port, and both `scripts/engine-cli.mjs` backends. The `ripple-filter` scenario (new 24x18, red canvas, blue speck, Ripple amount 10 wavelength 30, undo) is the 63rd app case. Browser parity was 5 cases / 4752 pixels / 0 mismatches; headless Edge recorded one `ripple` call with no fallback notice; scenario-rs gate 64/64; original and facade replay 63/63; worktree front-door replay 63/63 at 0.0 % fallback (0/63) and `app lift` passed every check on a lifted copy. CI is green 81 files / 826 tests, cargo workspace 723 pass, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-120 - Wave filter joins whole-app recording

Wave routes through `Engine::wave` when the WASM module is preloaded. Safe `src/engine/filters2.ts` `waveWithWasm` builds a one-layer Document from the target grid, serializes it, calls `Engine::wave` with rect, amplitude, wavelength and phase, reads back the project and copies the full canvas with `readRect`/`writeRect`; errors stay in TypeScript. Rust `guazzo-core/src/filters2.rs` `wave` now uses `js_round` instead of `.round()` so JS halfway ties land on the same pixel. The `wavefilter` op was added to `engine-scenario.ts`, the gated `scenario-rs` port, and both `scripts/engine-cli.mjs` backends. The `wave-filter` scenario (new 24x18, red canvas, blue speck, Wave amplitude 10 wavelength 60, undo) is the 64th app case. Browser parity was 5 cases / 8640 pixels / 0 mismatches; headless Edge recorded one `wave` call with no fallback notice; scenario-rs gate 65/65; original and facade replay 64/64; worktree front-door replay 64/64 at 0.0% fallback (0/64) and lift passed every check on a lifted copy. Protected `src/main.ts` was not edited. CI is green 81 files / 826 tests, cargo workspace 723 pass, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-121 - Polar Coordinates joins whole-app recording

Polar Coordinates routes through `Engine::polar_coordinates` when the WASM module is preloaded. Safe `src/engine/filters2.ts` `polarCoordinatesWithWasm` builds a one-layer Document from the target grid, serializes it, calls the engine with the rect and mode (`rect-to-polar`/`polar-to-rect`), reads back the project and copies the full canvas with `readRect`/`writeRect`; errors stay on the original TypeScript path. The Rust core `polar_coordinates` now uses `js_round` instead of `.round()` so JS halfway ties land on the same pixel. The `polarcoordinatesfilter` op was added to `engine-scenario.ts`, the gated `scenario-rs` port (with `PolarMode`), and both `scripts/engine-cli.mjs` backends. The `polar-coordinates` scenario (new 24x18, red canvas, blue speck, Polar Coordinates rect-to-polar then polar-to-rect, undo) is the 65th app case. Browser parity was 5 cases / 8640 pixels / 0 mismatches; headless Edge recorded one `polar_coordinates` call with no fallback notice; scenario-rs gate 66/66; original and facade replay 65/65; worktree front-door replay 65/65 at 0.0% fallback (0/65) and lift passed every check on a lifted copy. Protected `src/main.ts` was not edited. CI is green 81 files / 826 tests, cargo workspace 723 pass, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-122 - Pixelate joins whole-app recording

Pixelate (Mosaic) routes through `Engine::pixelate` when the WASM module is preloaded. Safe `src/engine/filter.ts` `pixelateWithWasm` builds a one-layer Document from the target grid, serializes it, calls the engine with a rect and amount, reads back the project and copies the full canvas with `readRect`/`writeRect`; errors and masked fills stay in TypeScript. The `pixelatefilter` op was added to `engine-scenario.ts`, the gated `scenario-rs` port, and both `scripts/engine-cli.mjs` backends. The `pixelate-filter` scenario (new 24x18, red canvas, blue speck, Pixelate amount 8, undo) is the 66th app case. Browser parity was 5 cases / 8640 pixels / 0 mismatches (4 routed calls; the off-canvas case has no rect); headless Edge recorded one `pixelate` call with no fallback notice; scenario-rs gate 67/67; original and facade replay 66/66; worktree front-door replay 66/66 at 0.0% fallback (0/66) and lift passed every check on a lifted copy. Protected `src/main.ts` was not edited. CI is green 81 files / 826 tests, cargo workspace 723 pass, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-123 - Classic Blur, Sharpen and Unsharp Mask join whole-app recording

Classic neighbour filters route through `Engine::classic_filter` when the WASM module is preloaded. Safe `src/engine/filter.ts` `classicFilterWithWasm` builds a one-layer Document from the target grid, serializes it, calls the engine with a rect, kind and amount, reads back the project and copies the full canvas with `readRect`/`writeRect`; errors, masked fills and fractional rects stay in TypeScript. The `classicfilter` op was added to `engine-scenario.ts`, the gated `scenario-rs` port, and both `scripts/engine-cli.mjs` backends. The `classic-filters` scenario (new 24x18, red canvas, blue speck, Gaussian Blur 4, Sharpen 50, Unsharp Mask 50, undo) is the 67th app case. Browser parity was 15 cases / 25920 pixels / 0 mismatches (9 routed calls; fractional and off-canvas rects stay TS); headless Edge recorded one `classic_filter` call with no fallback notice; scenario-rs gate 68/68; original and facade replay 67/67; worktree front-door replay 67/67 at 0.0% fallback (0/67) and lift passed every check on a lifted copy. Protected `src/main.ts` was not edited. CI is green 81 files / 826 tests, cargo workspace 723 pass, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-124 - Add Noise joins whole-app recording

Add Noise routes through `Engine::classic_filter` with `kind: "noise"` when the WASM module is preloaded.
Safe `src/engine/filter.ts` `classicFilterWithWasm` builds a one-layer Document from the target grid, serializes it,
calls the engine with a rect, kind and amount, reads back the project and copies the full canvas with
`readRect`/`writeRect`; errors, masked fills and fractional rects stay in TypeScript (Rust truncates rects to i64).
The `noisefilter` op was added to `engine-scenario.ts`, the gated `scenario-rs` port, and both
`scripts/engine-cli.mjs` backends. The `noise-filter` scenario (new 24x18, red canvas, blue speck, Add Noise 25,
undo) is the 68th app case. Browser parity was 5 cases / 8640 pixels / 3 routed calls / 0 mismatches (fractional
and off-canvas rects stay TS); headless Edge recorded one `classic_filter` call with no fallback notice;
scenario-rs gate 69/69; original and facade replay 68/68; worktree front-door replay 68/68 at 0.0% fallback
(0/68) and lift passed every check on a lifted copy. Protected `src/main.ts` was not edited. CI is green 81 files /
826 tests, cargo workspace 723 pass, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain
deferred by ADR-071.

## ADR-125 - Destructive adjustments join whole-app recording

Destructive adjustments (Invert, Posterize, Threshold, Grayscale) route through `Engine::adjust`: the new core `apply_adjust_to_grid` compiles an adjustment spec and applies it over allocated tiles, while safe `src/engine/adjust.ts` `adjustWithWasm` uploads a one-layer Document, calls the engine and copies the full canvas back; `grayscale` maps to Rust `desaturate`, and masked or fractional rects stay on TypeScript. The `adjustment` op was added to `engine-scenario.ts`, the gated `scenario-rs` port, and both `scripts/engine-cli.mjs` backends. The `adjustments` scenario (new 12x9, red canvas, blue speck, Invert, Posterize 4, Threshold 128, Grayscale, undo) is the 69th app case. Browser parity was 5 cases / 2160 pixels / 4 routed calls / 0 mismatches; headless Edge recorded one `adjust` call with no fallback notice; scenario-rs gate 70/70; original and facade replay 69/69; worktree front-door replay 69/69 at 0.0% fallback (0/69) and lift passed every check on a lifted copy. Protected `src/main.ts` was not edited. CI is green 81 files / 826 tests, cargo workspace 723 pass, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-126 - Quick Selection joins whole-app recording

Quick Selection (the add/subtract wand brush) now has a read-only `quickselect` op in the whole-app harness. The TypeScript oracle and the gated `scenario-rs` port both run `magicWand` and union or subtract its mask into the live selection, but only inside the region bbox -- matching the browser Quick Selection brush, which deliberately ignores the antialias fringe outside that box. The WASM facade initially combined selection coverage over the whole canvas and drifted by one erased pixel; `Engine::quick_select` now does the bbox-limited combination in Rust, so the facade replays byte-for-byte. No browser route was added because `quickDab` lives in protected `src/main.ts`; the Magic Wand and selection-edit routes already cover the same engine paths in the browser. The `quick-select` scenario (new 12x9, red canvas, blue speck, add at the red field, add at the blue speck, subtract at the blue speck, Delete, undo) is the 70th app case. Scenario-rs gate passes 71/71; original, facade and front-door replay pass 70/70 with 0.0% fallback (0/70), and `app lift` passes every check on a lifted copy. CI is green 81 files / 826 tests, cargo workspace 723 pass, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-127 - Simple adjustments join whole-app recording

Brightness, Contrast, Saturation and Hue now run through Rust WASM and join whole-app recording. The new core `apply_simple_adjust_to_grid` in `guazzo-core/src/adjust.rs` mirrors `src/engine/adjust.ts::adjustPixel` byte for byte, including TypeScript-exact HSL conversion helpers (`ts_hsl_from_rgb`, `ts_hue2rgb`, `ts_hsl_to_rgb`) and `to_u8_clamped` (Uint8ClampedArray round-half-even). `guazzo-wasm::Engine::simple_adjust` applies it to the active layer with a per-kind history label; safe `src/engine/adjust.ts` gained `simpleAdjustWithWasm` with TypeScript fallback on masked, fractional-rect and error cases. The `simpleadjust` op was added to `engine-scenario.ts`, the gated `scenario-rs` port and both `scripts/engine-cli.mjs` backends. The `simple-adjustments` scenario (new 12x9, red canvas, blue speck, Brightness 40, Contrast 30, Saturation -60, Hue 120, undo) is the 71st app case. Browser parity: 20 cases across four kinds and five rects, 16 routed calls (fractional and off-canvas stay TS), 0 pixel mismatches; headless Edge recorded one `simple_adjust` call with no fallback notice. Scenario-rs gate 72/72; original and facade replay 71/71; worktree front-door replay 71/71 at 0.0% fallback (0/71) and lift passed every check on a lifted copy. Protected `src/main.ts` was not edited. CI is green 81 files / 826 tests, cargo workspace 723 pass, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-128 - Copy, Cut and Paste join whole-app recording

The internal clipboard now has read-only `copy`, `cut` and `paste` ops in `engine-scenario.ts`, a gated `scenario-rs` port arm and both `engine-cli.mjs` backends. Copy reads the active layer (or the composite when `merged` is set) over the selection bbox and multiplies alpha by selection coverage; Cut copies then clears under the selection as one undoable `Cut` step; Paste adds a centred layer from the middle of the clipboard (cropping oversized clips without row shear) as one undoable `Add Layer` step. `Engine::clipboard_copy`, `clipboard_cut` and `clipboard_paste` keep the clipboard in Rust and reproduce the browser semantics exactly; no browser route was added because `quickDab`/clipboard call sites live in protected `src/main.ts`, whose engine paths are already covered. The `clipboard` scenario (new 12x9, red canvas, blue speck, rect selection, Copy, Cut, Paste, undo) is the 72nd app case. The facade initially drifted by one erased pixel when it composed coverage over the whole canvas; bbox-limited Rust methods fixed it. Scenario-rs gate passes 73/73; original, facade and front-door replay pass 72/72 with 0.0% fallback (0/72), and `app lift` passes every check on a lifted copy. CI is green 81 files / 826 tests, cargo workspace 723 pass, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-129 - Layer Opacity runs through Rust and joins whole-app recording

Layer Opacity now routes through `Engine::set_layer_opacity` via safe `src/ui/layerops.ts` `setLayerOpacityWithWasm`; unchanged, masked and error cases stay on TypeScript. The `opacity` op joins `engine-scenario.ts`, the gated `scenario-rs` port and both `engine-cli.mjs` backends; the `layer-opacity` scenario is the 73rd app case. Fractional-opacity parity exposed a 1-LSB difference between TS `overNormal` and Rust `composite_pixel_f64`; `guazzo_core::document::blend_into` now special-cases normal mode to mirror TS exactly (0 pixel differences, `w_s` naming). Browser parity: 5 cases / 4 routed calls / 0 mismatches; headless Edge recorded one `set_layer_opacity` call with no fallback notice. Scenario-rs gate 74/74; original/facade replay 73/73; worktree front-door replay 73/73 at 0.0% fallback (0/73) with lift all checks on a lifted copy. Protected `src/main.ts` was not edited. CI 81 files / 826 tests, cargo 723 pass, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-130 - Magic Eraser joins whole-app recording

Magic Eraser now has a recorded scenario: the `erase_region` op joins `engine-scenario.ts`, the gated `scenario-rs` port and both `engine-cli.mjs` backends, plus `Engine::magic_erase` on the WASM facade (mirroring the `flood` method with clip-mask support via `SelectionMask: PixelMask`). The `magic-erase` scenario is the 74th app case; the unit suite is 75 cases. Scenario-rs gate 75/75; original and facade replay 74/74. Note: no browser/WASM UI route was added because `magicErase` lives in protected `src/main.ts`; Magic Eraser stays TypeScript-only in the browser with the TS fallback intact. Workspace formatting must use `cargo fmt --all` (the workspace root has no standalone targets). Full gates remain green: CI 81 files / 826 tests, cargo 723 pass, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-131 - Layer Groups join whole-app recording

The `new_group_above`, `group_layer` and `ungroup` ops now join `engine-scenario.ts`, the gated `scenario-rs` port and both `engine-cli.mjs` backends; the `layer-groups` scenario is the 75th app case and the unit suite is 76 cases. No WASM facade or core change was needed: the group methods already existed in `Engine`/`Document`, and the browser route already exists in protected `src/main.ts` via `groupAuthoringItems()` / `rustGroupEdit()` calling the WASM group_edit methods (labels "New Group", "Group Layers", "Ungroup"), so no protected file was edited. Parity was checked: TS and Rust both insert bottom-first, traverse pre-order, default groups to isolated (passThrough off), and land on the same tree/active layer; TS `engine-cli.mjs` direct transcripts are byte-identical across the TS and WASM backends. Scenario-rs gate 76/76; original and facade replay 75/75. Workspace formatting requires `cargo fmt --all`; `cargo fmt --manifest-path rust/Cargo.toml -- --check` must put `--manifest-path` before `--`. Full gates remain green: CI 81 files / 826 tests, cargo 723 pass, clippy clean, test-engine ok, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-132 - Select All and Deselect join whole-app recording

Browser Select All (Ctrl+A) and Deselect (Ctrl+D) are now recorded. `select_all` builds a full-canvas `SelectionMask` (`select_rect(0,0,w,h)` on the facade), `deselect` clears it (`this.selection = null` on TypeScript, `self.selection = None` on the gated Rust port). The facade `clear_selection` is Delete-under-selection, so a separate trivial `deselect()` method was added to `guazzo-wasm` with no edit or history. The `select-all-deselect` scenario is the 76th app case; the unit suite is 77 cases. Direct TS/WASM CLI transcripts are byte-identical; scenario-rs gate 77/77; original and facade replay 76/76; worktree front-door replay 76/76 at 0.0% fallback (0/76) with lift all checks on a lifted copy. Protected `src/main.ts` was not edited. Full gates remain green: CI 81 files / 826 tests, cargo 722 unit tests plus doctest, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-133 - Layer Rename joins whole-app recording

Layer renaming now has a recorded scenario: `guazzo_core::document::Document::set_layer_name` and WASM `Engine::rename_layer` were added, and the `rename` op joins `engine-scenario.ts`, the gated `scenario-rs` port and both `engine-cli.mjs` backends, all producing the exact label `Rename <before> → <after>` (unicode arrow U+2192). The `layer-rename` scenario is the 77th app case; the unit suite is 78 cases. Scenario-rs gate 78/78; original and facade replay 77/77; front-door replay 77/77 at 0.0% fallback (0/77) with lift all checks on a lifted copy. Browser rename remains TypeScript-only because it lives in protected `src/ui/layerspanel.ts` / `src/main.ts` (TS fallback intact). Full gates remain green: CI 81 files / 826 tests, cargo 723 pass, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-134 - Content-Aware Fill runs through Rust and joins whole-app recording

Content-Aware Fill (Smart Fill) now routes through `Engine::content_aware_fill` via a safe `src/engine/heal.ts` `contentAwareFillWithWasm` helper; masked, unchanged and error cases stay on TypeScript. The `content_fill` op joins `engine-scenario.ts`, the gated `scenario-rs` port and both `engine-cli.mjs` backends; the `smart-fill` scenario is the 78th app case (79 unit cases). Scenario-rs gate 79/79; original/facade replay 78/78. Protected files were not edited: the browser command lives in protected `src/main.ts` and the new route is entirely in safe `heal.ts`. Full gates remain green: CI 81 files / 826 tests, cargo 723 pass, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-135 - Smart Objects route through Rust and join whole-app recording

Convert To Smart Object and Rasterize Smart Object now run through `Engine::convert_to_smart` / `Engine::rasterize_smart` via safe `src/engine/smart.ts` `smartSourceFromGridWithWasm`; the browser path keeps the TypeScript fallback and protected `src/main.ts` was not edited. History labels use the EM DASH form `Convert to Smart Object — <name>` and `Rasterize Smart Object — <name>`. The `smart_convert` / `smart_rasterize` ops join `engine-scenario.ts`, the gated `scenario-rs` port and both `engine-cli.mjs` backends; `smart-objects` is the 79th app case and the unit suite is 80 cases. Scenario-rs gate 80/80; original/facade replay 79/79. Full gates green: CI 81 files / 826 tests, cargo 723 pass, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-136 - Magic Eraser routes through Rust in the browser

Browser Magic Eraser now runs through the Rust WASM engine via a safe indirect route in `src/engine/flood.ts` (`eraseRegionWithWasm`); protected `src/main.ts` was not edited. The route builds a temp one-layer Document, copies the selection mask into `set_selection_alpha`, calls `Engine::magic_erase`, reads the grid back and falls back to TypeScript whenever the module is absent or an error occurs. No new scenario or op was needed because `erase_region` was already recorded (ADR-130), so counts stay at 79 app / 80 unit cases, 79/79 replay and 0.0% (0/79) fallback. Parity probe: 16x12 buffer, 30 erased pixels, TS and WASM SHA-256 identical (5e4453...). Headless Edge `?engine=wasm` proved the preloaded module calls `magic_erase` and records history label `Magic Eraser` with no fallback notice. Full gates green: CI 81 files / 826 tests, cargo 723 pass, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-137 - Layer Effects join whole-app recording

Layer Styles now round-trip through the recording harness. `engine-scenario.ts` gained an `effects_set` op using TS `normalizeLayerEffects`, the gated `scenario-rs` port uses Rust `normalize_layer_effects`, the `engine-cli.mjs` TS and WASM backends mirror both, and a new WASM facade method `set_layer_effects(id, effects_json, label)` writes `layer.effects` via `layer_property`. The `layer-effects` scenario (12x9, blue rect x3/y2/w6/h5, drop shadow distance 3 size 1, undo) is the 80th app case; the unit suite is 81 cases. Hash changes c101f376... -> 740d8ea0... on effects_set and undo restores. Scenario-rs gate 81/81; original/facade replay 80/80; worktree front-door replay 80/80 at 0.0% (0/80) fallback with lift all checks on a lifted copy. This is recording-only: no browser UI route exists for layer styles and protected `src/main.ts` was not edited. Full gates green: CI 81 files / 826 tests, cargo 723 pass, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-138 - TIFF import routes through Rust and joins whole-app recording

TIFF file import now has a Rust path. A free WASM function `decode_tiff_wasm` decodes a buffer into JSON `{width,height,data:base64}` via `guazzo_core::tiff::decode_tiff`, and `Engine::tiff_import` writes it into the active layer with a `TIFF Import` history entry. Safe `src/engine/tiff.ts` `decodeTiffWithWasm` routes the browser importer through the preloaded module and falls back to the original TypeScript decoder on absence or error; protected `src/main.ts` was not edited. The `tiff_import` op joins `engine-scenario.ts`, the gated `scenario-rs` port and both `engine-cli.mjs` backends (the CLI now passes the WASM module into `WasmBackend`). New `rust/app-scenarios/tiff-import.json` uses a verified 2x2 uncompressed TIFF fixture and is the 81st app case; the unit suite is 82 cases. TS/WASM CLI transcripts byte-identical; hash e78d5ca6... changes on import and undo restores ed30771e.... Scenario-rs gate 82/82; original/facade replay 81/81; worktree front-door replay 81/81 at 0.0% (0/81) fallback with lift all checks on a lifted copy. Full gates green: CI 81 files / 826 tests, cargo 723 pass, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-139 - Layer Mask bake joins whole-app recording

Apply Layer Mask now round-trips through the recording harness. Rust core gained `set_mask_at` and `Document::bake_layer_mask`; the WASM facade gained `mask_bake(label)`; the `mask_bake` op was added to `engine-scenario.ts`, the gated `scenario-rs` port and both `engine-cli.mjs` backends. The `mask-bake` scenario (12x9, Art, red fill, half-canvas mask bake, undo) is the 82nd app case; unit suite is 83 cases. TS/WASM CLI transcripts are byte-identical; bake hash 80f52d92... with history `["Add Layer","Fill","Apply Layer Mask"]`, undo restores ed30771e.... Scenario-rs gate 83/83; original/facade replay 82/82; worktree front-door replay 82/82 at 0.0% (0/82) fallback with lift all checks on a lifted copy. This is recording-only: no safe browser route was added because protected `src/main.ts` calls `bakeLayerMask` directly; the TS engine stays runnable. Full gates green: CI 81 files / 826 tests, cargo 723 pass, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-140 - Layer Mask bake browser route through Rust

Apply Layer Mask now reaches the Rust engine from the browser through a safe indirect route in src/engine/document.ts (bakeLayerMaskWithWasm); protected src/main.ts was not edited. A WASM facade method apply_layer_mask(label) bakes the existing layer mask via Document::bake_layer_mask, and the safe route builds a temp one-layer Document carrying the grid and mask, calls apply_layer_mask, reads back the baked grid with readRect/writeRect, clears layer.mask/maskHide and falls back to TypeScript whenever the module is absent or an error occurs. No new scenario or op was needed because mask_bake was already recorded (ADR-139), so counts stay at 82 app / 83 unit cases, 82/82 replay and 0.0% (0/82) fallback. Parity probe: identical 12x9 red grid and half-canvas mask produced identical SHA-256 941c366225d028b1bfc683b7202f938bacd4935a2247978948268f11d29c7624 with maskCleared true. Full gates green: CI 81 files / 826 tests, cargo 723 pass, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-141 - setMaskAt routes through Rust in the browser

Mask coverage writes now route through the Rust WASM engine from safe src/engine/document.ts: setMaskAtWithWasm builds a temp one-layer Document carrying the mask, calls the new Engine::mask_set(x,y,value,label) which delegates to core set_mask_at via attach_mask, reads the tile back and falls back to TypeScript on any error. Protected src/main.ts was not edited. No new scenario or op was needed, so counts stay at 82 app / 83 unit cases, 82/82 replay and 0.0% (0/82) fallback. Parity probe: six coverage writes on a 12x9 mask, TS and forced-WASM hashes identical c917df3c40e4a3a2f13964b57d740934a9c6aa5b12a65f297b04721996cec190. A TypeScript strictness fix added a non-null assertion on the tile byte copy. Full gates green: CI 81 files / 826 tests, cargo 723 pass, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-142 - Layer Mask painting joins whole-app recording

Layer Mask painting now round-trips through the recording harness. engine-scenario.ts gained mask_set and mask_apply ops using TS createLayerMask/setMaskAt/bakeLayerMask, the gated scenario-rs port mirrors them with attach_mask/set_mask_at/bake_layer_mask, and both engine-cli.mjs backends match (WASM uses mask_set(BigInt(x),BigInt(y),value,label) and set_active_layer + apply_layer_mask). The mask-paint scenario (12x9, add Art, fill red whole, two mask_set at (3,3) and (4,3) with coverage 0, mask_apply, undo) is the 83rd app case; the unit suite is 84 cases. TS/WASM CLI transcripts are byte-identical, with step 003 hash d7cea49a..., step 004 hash 69218d15..., and step 005 adding Apply Layer Mask to history. Scenario-rs gate 84/84; original/facade replay 83/83; worktree front-door replay 83/83 at 0.0% (0/83) fallback with lift all checks on a lifted copy. Recording-only; protected src/main.ts was not edited. Full gates green: CI 81 files / 826 tests, cargo 723 pass, clippy clean, conformance 79/79. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-143 - Mask fill from selection joins whole-app recording

The `mask_fill` op fills a layer mask from the session selection. TS `fillMaskFromSelection` in safe `src/engine/document.ts`, a new Rust core `fill_mask_from_selection`, a new WASM `mask_fill_from_selection`, the gated `scenario-rs` port and both `engine-cli.mjs` backends now agree. The `mask-fill` scenario (12x9, add Art, fill red, select_rect 3,2,6,5, mask_fill, mask_apply, undo) is the 84th app case; the unit suite is 85 cases. The select_rect fixture had to use width/height keys because the TS oracle and CLI read those fields. CLI TS/WASM transcripts byte-identical; step 004 mask_fill hash 97ddbb06... with history ["Add Layer","Fill","Fill Mask From Selection"]. Scenario-rs gate 85/85; app record/replay/facade 84/84. Full gates green: CI 81 files / 826 tests, cargo 723 pass, clippy clean, conformance 79/79. Recording-only; protected `src/main.ts` was not edited. Goal remains open; macOS and signing remain deferred by ADR-071.

## ADR-144 - Browser mask fill from selection routes through WASM

Safe `src/engine/document.ts` adds `fillMaskFromSelectionWithWasm`: a temporary Document carries the existing mask, full-canvas coverage is uploaded with `set_selection_alpha`, `mask_fill_from_selection` writes the result, and the loaded mask tiles are copied back. The route is restricted to `hideOutside && priorDefault === 255` — the parity case proved in ADR-143. Hide-polarity masks (`priorDefault === 0`) and merge mode (`hideOutside === false`) stay on TypeScript. A Node probe against the built `guazzo_wasm` pkg found identical coverage and tile allocation for all three argument combinations, with exactly one WASM route call only in the enabled case; tile version/stamp counts differ because the Rust path writes once per tile, which only invalidates cache keys. Full gates green: CI 81 files / 826 tests, cargo 723 pass, clippy clean, conformance 79/79. Recording counts stay 84 app / 85 unit with 84/84 replay and 0.0 % (0/84) front-door fallback. Protected `src/main.ts` was not edited. Goal remains open; macOS and signing stay deferred under ADR-071.

## ADR-145 - Soft mask dab joins whole-app recording and the browser bridge

A new Rust core paint_mask_dab mirrors TypeScript paintMaskDab, including tile seeding, smoothstep falloff and one version bump per written tile. WASM Engine.mask_dab, a mask_dab op in engine-scenario.ts, the gated scenario-rs port and both engine-cli.mjs backends agree. The mask-dab scenario (12x9, add Art, fill red, two dabs at 4.5,3.5 and 6.5,5.5, mask_apply, undo) is the 85th app case; the unit suite is 86 cases. CLI TS/WASM transcripts are byte-identical, with step 003 hash bee366e2... and history [`Add Layer`,`Fill`,`Paint Mask`]. Safe src/engine/document.ts routes paintMaskDab through paintMaskDabWithWasm with a temp Document and copies changed tiles back; TypeScript remains the fallback. Scenario-rs gate 86/86; app record/replay/facade 85/85. Full gates green: CI 81 files / 826 tests, cargo 723 pass, clippy clean, conformance 79/79. Protected `src/main.ts` was not edited. Goal remains open; macOS and signing stay deferred under ADR-071.

## ADR-146 - Selection Smooth routes through WASM

The browser now routes Select > Modify Smooth through the Rust core. WASM Engine.smooth_selection wraps guazzo-core smooth_selection (contract of expand), and safe src/engine/selectops.ts calls it via smoothWithWasm with a temp Engine, uploading selection alpha and copying the alpha back; TypeScript expand/contract remains the fallback on any error. The existing smoothselection op, gated port and both CLI backends are unchanged, so recording counts stay 85 app / 86 unit, 85/85 replay and 0.0% (0/85). Parity probe: routed=1, identical=true, diff=0. Scenario-rs gate 86/86; app replay original and facade 85/85. Full gates green: CI 81 files / 826 tests, cargo tests, clippy, test-engine, conformance 79/79. Protected files untouched. Goal remains open; macOS and signing stay deferred under ADR-071.

## ADR-147 - Text spans metadata joins whole-app recording

The `text_meta` op writes layer text metadata (per-character spans and multi-line text) in the TypeScript oracle, both `engine-cli.mjs` backends and the gated `scenario-rs` port. The WASM facade gained `Engine::text_meta` so the Rust backend keeps history instead of rebuilding the engine; the port restores the active layer by index after `deserialize_project` reassigns layer IDs. The `text-spans` scenario (12x9, Art, red fill, two text_meta steps with bold/italic/underline/strike and a second line, save, load, undo) is the 86th app case; the unit suite is 87 cases. CLI TS/WASM transcripts are byte-identical; step 003 hash ed30771e... with history `["Add Layer","Fill","Text Spans"]`. Scenario-rs gate 87/87; app replay 86/86 original and facade. Full gates green: CI 81 files / 826 tests, cargo tests, clippy, test-engine, conformance 79/79. Protected files untouched. Goal remains open; macOS and signing stay deferred under ADR-071.

## ADR-148 - Browser layer rename routes through WASM

With the user authorizing the eight protected TS files, layer rename now goes through Rust in the browser. src/engine/wasm.ts gained renameLayerWithWasm and the wasmRenameLayer alias; src/main.ts gained the WasmAdapter field, wrapper, renameLayerThroughEngine helper (using rustLayerFlag and the existing Engine::rename_layer) and a LayersPanel deps hook; src/ui/layerspanel.ts makes the inline rename commit async and returns early when Rust handled the edit, keeping the local undo path as fallback. The protected LayersPanel test fixtures and src/engine/wasm.ts interface were updated so typecheck and CI stay green. The existing rename op, gated port and both CLI backends already recorded the exact Rename <before> to <after> label, so the layer-rename scenario needs no new case: counts stay 86 app / 87 unit, 86/86 replay, 0.0% (0/86) fallback and gate 87/87. CLI TS/WASM transcripts byte-identical (step 003 hash ed30771e...). Full gates green: CI 81 files / 826 tests, cargo tests, clippy, test-engine, conformance 79/79. Goal remains open: Quick Mask/Paint Mask and layer-effects UI still TS-only; macOS and signing remain deferred by ADR-071.

## ADR-149 - Quick Mask painting routes through WASM

Quick Mask dabs now paint the session selection through the Rust WASM engine before falling back locally. Engine::selection_dab mirrors the hard circular brush in protected src/main.ts; safe src/engine/mask.ts quickMaskDabWithWasm uploads the current alpha, paints through WASM and reads back the full selection including zeroes so a dark brush protects pixels. The quickmask_dab op is present in the oracle, both CLI backends and the gated scenario-rs port; the quick-mask-dab scenario is the 87th app case. Selection is session state, so project hashes and history stay unchanged. Verification: CLI TS/WASM transcripts identical, focused tests 60 pass, scenario gate 88/88, app replay 87/87 original and facade, CI 81 files / 826 tests, fmt/cargo test/clippy/test-engine clean, conformance 79/79. Protected test typecheck issues and a duplicate declaration encountered on the way were fixed; layer-effects UI was not found in src (effects arrive via engine/PSD import). macOS and signing remain deferred by ADR-071. Goal remains open.

## ADR-150 - Select and Mask refinement routes through WASM

The Select and Mask command now refines the session selection through Rust before falling back locally. Safe src/engine/refine.ts gained refineSelectionWithWasm, which builds a one-layer temp Document from the active-layer pixels, uploads the selection alpha, calls Engine::refine_selection and reads the refined alpha back into a new SelectionMask; TypeScript refinement remains the fallback on any error. The existing refine op, gated scenario-rs port, both engine-cli.mjs backends and refine-selection recording scenario are unchanged, so counts stay 87 app / 88 unit, 87/87 replay and 0.0% (0/87) front-door fallback. Parity probe: routed=1, identical=true, diff=0. Scenario gate 88/88; app replay 87/87 original and facade. Full gates green: CI 81 files / 826 tests, fmt, cargo test, clippy, test-engine, conformance 79/79. No protected file needed an edit for this route. Goal remains open: macOS and signing stay deferred by ADR-071.

## ADR-151 - Free Transform routes through WASM

Protected src/engine/transform.ts now routes Free Transform through WASM when the layer has neither a mask nor a text recipe: Rust transforms masks around their own bbox and handles text recipes differently, so those layers keep the TypeScript path. A one-layer temporary Document is serialized, transformed with the existing Engine::transform method, and read back; the TS algorithm remains the fallback. No Rust, op, port or scenario change was needed because the transform op, gated port, both CLI backends and the transform-tool scenario already cover recording. Counts stay 87 app / 88 unit cases, 87/87 replay, 0.0 % fallback (0/87), gate 88/88. Parity probe routed=1 identical=true diffs=0; full gates green: CI 81 files / 826 tests, cargo tests, clippy, wasm smoke and conformance 79/79. Goal remains open; macOS and signing stay deferred under ADR-071.



## ADR-152 - Perspective Crop routes through WASM

Perspective Crop now runs through the Rust engine in the browser: safe src/engine/wasm.ts gained perspectiveWithWasm and the wasmPerspective alias, and protected src/main.ts tries that route inside applyPerspectiveNow before falling back to TypeScript perspectiveCrop. No Rust or recording change was needed: the existing perspective op, gated port, both CLI backends and perspective-crop scenario already cover it. Counts stay 87 app / 88 unit, 87/87 replay, 0.0 % fallback (0/87), gate 88/88. CI 81 files / 826 tests, fmt/test/clippy/test-engine 0, conformance 79/79; app replay 87/87 original and facade. Goal remains open; macOS and signing remain deferred under ADR-071.

## ADR-153 - Current-source unsigned bundles rebuilt

The accepted ADR-071 artifacts remain untouched. Fresh unsigned 1.18.14 bundles were built from the current Rust sources into isolated paths: dist/current-source-1.18.14-windows-x64.zip (5,352,850 bytes, SHA256 BBB7989EEA1FE73B8C51B7EEB4C0E5A30CFDA1068A3736300759B943D4067686) and dist/current-source/Guazzo-1.18.14-linux-x86_64.tar.gz (8,339,374 bytes, SHA256 6C58BBEFB064B248235792AD6DB2ADE60FEDC1E98145BBC364414206B362226E). The Windows ZIP was staged from cargo build -p guazzo-app --release and contains Guazzo.exe, LICENSE, NOTICE, README.md and THIRD-PARTY-NOTICES.md. The Linux tarball was built in Docker with rust:1.99-slim-bookworm; the extracted binary starts and exits cleanly, failing only because no WAYLAND/DISPLAY is set. macOS and signing remain deferred under ADR-071.

## ADR-154 - Layer effects UI routes through WASM

A Layer Style modal is now reachable from the Layers card FX button and the layer context menu. It edits all eight editable style families (drop shadow, inner shadow, outer glow, inner glow, bevel, colour overlay, gradient overlay and stroke) through normalizeLayerEffects. When the WASM engine is enabled, setLayerEffectsWithWasm in src/engine/wasm.ts calls Engine.set_layer_effects through wasmSetLayerEffectsCall and rustLayerFlag; otherwise the original TypeScript engine applies layer.effects and records a propertyCommand. The existing effects_set op, gated port, both CLI backends and layer-effects recording scenario already cover this operation, so recording counts stay 87 app / 88 unit, 87/87 replay, 0.0 % fallback (0/87), gate 88/88. CI 81 files / 826 tests, fmt/test/clippy/test-engine 0, conformance 79/79; app replay 87/87 original and facade. Protected src/main.ts was edited under the user authorization for UI routes; macOS and signing remain deferred under ADR-071.

## ADR-155 - Fresh unsigned release built in a clean folder

A fresh 1.18.14 unsigned release was staged in `rust/dist/fresh-1.18.14/` from the current source after ADR-154 and all five review passes. Windows: `Guazzo-v1.18.14.zip` (6,162,659 bytes, sha256 0b690d57dd404306828b08e8af1f02aa3f1819c08031221c28b9649a0fed7e93) rebuilt with `cargo build -p guazzo-app --release`. Linux: `Guazzo-1.18.14-linux-x86_64.tar.gz` (8,341,283 bytes, sha256 0644b70b985e0e8929d9604f477d9966cf4ae3e9c05ed4720b87c74b8f3c63b8) built in Docker `rust:1.99-slim-bookworm`; the extracted binary starts and fails only on missing display. The canonical release scripts stayed untouched because the tree is dirty and signing is deferred under ADR-071; accepted ADR-071 and ADR-153 artifacts were not overwritten.

## ADR-156 - Native egui layout mirrors the browser workspace

The native front end now uses the browser-style workspace: a scrollable 52px left tool rail with all 38 tools and Quick Mask, a single-row top tool-options bar, the centre canvas, and a scrollable 286px right stack of collapsible panels (Layers, History, Histogram, Info, Adjustments, Tonal, Filters, Colour). The dark palette is unchanged. `cargo check -p guazzo-app`, `cargo fmt --all` and `cargo clippy -p guazzo-app --all-targets -- -D warnings` are green. The release was rebuilt from this source: `rust/dist/fresh-1.18.14/Guazzo-v1.18.14.zip` (6,171,450 bytes, sha256 0982c359cad3798d3235f48a24b7653e30a5060d06632cdc8e2069f95d79ad12, verifyArchive ok) and `rust/dist/fresh-1.18.14/Guazzo-1.18.14-linux-x86_64.tar.gz` (8,336,552 bytes, sha256 e55c0ba26976831f5df8310b28c436c75446d7b3c21b54f86371bbfc917d20fb; binary fails only on missing display). No engine, recording or gate counts change: 87 app / 88 unit cases, 87/87 replay, 0.0% (0/87), gate 88/88. macOS bundle and signing remain deferred under ADR-071.

## ADR-157 - Native tool rail and menu refinements

The native egui front end now shows an icon for every tool on the left rail, with a compact/uncompact toggle that switches between one and two columns, and the foreground/background colour pickers at the bottom of the rail. File operations were removed from the top toolbar because they are already in the File menu. Top menu dropdowns now switch on hover via a stable-id `top_menu_button` helper and `MenuState::from_ui`, and the Filter dropdown is scrollable. The tool settings bar is one line with a rightmost `›` overflow menu. `cargo check`, `cargo fmt --all` and `cargo clippy -p guazzo-app --all-targets -- -D warnings` are green. The release was rebuilt from this source: `rust/dist/fresh-1.18.14/Guazzo-v1.18.14.zip` (6,190,453 bytes, sha256 bf1368894458e16c99cebfff3faaf2a013a40e81cb7fc05cb6bcee7efbe876da, verifyArchive ok) and `rust/dist/fresh-1.18.14/Guazzo-1.18.14-linux-x86_64.tar.gz` (8,351,911 bytes, sha256 76ec68cca99030a765188977717ce36b01019b7ec87108b01ccfe0c9e0b3d5b8; binary starts and fails only on missing display). Counts unchanged: 87 app / 88 unit cases, 87/87 replay, 0.0% (0/87), gate 88/88. macOS and signing remain deferred under ADR-071.

## ADR-158 - Readable native tool icons and Layers panel

Replaced the missing-glyph Unicode tool icons with procedurally drawn egui line icons (`draw_tool_icon`), so all 38 tools render visibly instead of empty squares. The rail compact toggle moved into the always-visible top toolbar (`<`/`>`), so it stays reachable on narrow windows. The Layers panel now mirrors app-single.html: panel-level Blend and Opacity controls, per-layer eye/thumbnail/lock/mask buttons, an FX badge, and a footer of action buttons (new, duplicate, raise, lower, merge, style, delete). Rust-only UI change; no engine, recording or WASM changes. Fresh release restaged from current source: Windows `Guazzo-v1.18.14.zip` SHA256 84c64cd66f3fc414b342a413009d74540d0044244f67a2e5b56409c5b222a51c; Linux `Guazzo-1.18.14-linux-x86_64.tar.gz` SHA256 a3df35deea4a8d05e17cb42fa99a8f6fe3ebfad7fa0dcb187f8fdda3068f19f0. `cargo check`, `cargo fmt --all` and `cargo clippy -p guazzo-app --all-targets -- -D warnings` all pass. Counts unchanged: 87 app / 88 unit cases, 87/87 replay, 0.0% (0/87), gate 88/88.

## ADR-159 - Native tool rail uses the browser icon set

The native egui rail now renders the same 24x24 stroke icons as app-single.html, generated into guazzo-app/src/icons_data.rs from src/ui/icons.ts. Tool buttons shrank to 26x26. The compact toggle was removed from the left rail and placed at the rightmost edge of the toolbar via a right-to-left layout so it stays reachable on narrow windows.

## ADR-160 - Canvas text editing follows Photoshop conventions

The Text tool now creates an on-canvas bounding box instead of a separate text popup: a dashed four-segment rectangle with four corner handles and a rotate handle, an inline multiline TextEdit, and Apply/Cancel buttons on the box. Dragging inside moves the box, corners resize it, the top handle rotates it. Commit rasterises and stamps the layer with angle-aware raster rotation and stores the angle in the text recipe; the original dialog path remains available for rich runs.

## ADR-161 - Native UI corrections from user review

The compact tool-rail toggle is back at the top of the left rail, and the toolbar overflow menu is labelled with three dots so it is visible as the tool-options affordance. Canvas text now commits with Enter and cancels with Escape, with no Apply/Cancel buttons, and shows a live rasterised preview rendered at the box position and rotation. Duplicate tool pictograms were replaced with distinct hand-authored icons for Magic Eraser, Burn, Sharpen and Smudge. Recording counts are unchanged: 87 app / 88 unit cases, 87/87 replay, 0.0% (0/87), gate 88/88.

## ADR-162 - Canvas text edits stay true to their box

Canvas text now keeps its box and its pixels in agreement: rotated layers reopen with their saved angle, hit-testing follows the rotated rectangle, and committed stamps are offset to account for the expanded rotated raster. The box height auto-fits the raster, the preview is centred on the box, and resize/rotate drags use coordinates local to the rotated box so opposite corners stay anchored. Enter commits and Escape cancels as before.

## ADR-163 - Text tool rewritten around shared rasterisation

The native Text tool now handles keyboard input directly on the canvas: Event::Text and Paste insert text; Backspace, Delete, arrows, Home and End edit; Enter applies and Escape cancels. The invisible TextEdit overlay was removed as the source of the caret/preview mismatch. One rasterisation path now drives the live preview, the blinking caret position and the committed pixels. Research basis: storytold/artcraft (shared measurement, dashed box, transform handles) and Adobe Photoshop (direct typing, dashed reflow box, separate transform). No engine or recording change; counts stay 87 app / 88 unit, 87/87 replay, 0.0 % (0/87), gate 88/88.

## ADR-164 - Canvas text typing focus restored

Typing did nothing after the rewrite because keyboard events were only processed while the canvas painter response had focus, and focus was never requested. Focus is now requested on the canvas response whenever a text box is active and events are processed unconditionally. Gates green: cargo check/fmt/clippy 0, CI 81 files / 826 tests. Fresh unsigned bundles: Windows 84c64cd66f3fc414b342a413009d74540d0044244f67a2e5b56409c5b222a51c, Linux a3df35deea4a8d05e17cb42fa99a8f6fe3ebfad7fa0dcb187f8fdda3068f19f0.

## ADR-165 - Canvas text edits survive every frame
Keyboard edits were being dropped when the overlay hit its handled branch. The overlay now stores the mutated box whenever a canvas text box still exists; Escape and Enter clear it first. Rust gates and CI green; fresh unsigned bundles rebuilt (Windows 84c64cd66f3fc414b342a413009d74540d0044244f67a2e5b56409c5b222a51c, Linux a3df35deea4a8d05e17cb42fa99a8f6fe3ebfad7fa0dcb187f8fdda3068f19f0). Counts unchanged 87 app / 88 unit, 87/87 replay, 0.0% (0/87), gate 88/88.

## ADR-166 - Caret alignment and per-tool options in the native UI

The canvas text caret now measures the prefix and current line with the same wrap width as the preview and positions itself relative to the preview raster, so its size and alignment follow the rendered text (Left/Center/Right). The native top bar is now contextual: brush-like tools keep Size/Hardness/Opacity/Flow, Gradient shows Linear/Radial, From/To colours with alpha and Angle, and other tools show their own name; Undo/Redo/All/None/Invert stay persistent. Gradient alpha and angle states are wired into apply_gradient. Gates: cargo check/fmt/clippy 0, CI 81 files / 826 tests. Counts unchanged 87 app / 88 unit, 87/87 replay, 0.0 % (0/87), gate 88/88. Windows zip SHA256 84c64cd66f3fc414b342a413009d74540d0044244f67a2e5b56409c5b222a51c; Linux tarball SHA256 a3df35deea4a8d05e17cb42fa99a8f6fe3ebfad7fa0dcb187f8fdda3068f19f0.

## ADR-167 - Contextual options for every native tool

Every Tool variant now has its own contextual control strip in the native top bar. Brush-like tools keep Size/Hardness/Opacity/Flow and add Scatter/Count, pattern controls, tolerance/reset or read-only mode chips as appropriate; Shape exposes Fill/Stroke/Width and Sides/Radius; Fill exposes Tolerance/Opacity; Text exposes font, style, alignment, size and colour; Eyedropper/Sampler expose sample size and Clear; Patch/Note/Crop/Perspective/Count/Ruler/Move/selection tools expose their own hints or actions. Undo/Redo/All/None/Invert stay persistent. New backing state (eyedropper_size, shape_sides, shape_radius, shape_stroke_width) is wired into sampling, bucket fill and shape rendering. Controls without native state (Contiguous, Clone Aligned, marquee shape, pen freeform, brush tip/smooth/airbrush/pressure/second tip, mode dropdowns) are shown as read-only hints. Fresh unsigned 1.18.14 bundles: Windows zip SHA256 84c64cd66f3fc414b342a413009d74540d0044244f67a2e5b56409c5b222a51c, Linux tarball SHA256 a3df35deea4a8d05e17cb42fa99a8f6fe3ebfad7fa0dcb187f8fdda3068f19f0. Counts unchanged 87 app / 88 unit, 87/87 replay, 0.0 % (0/87), gate 88/88. Goal dismissed; macOS/signing deferred under ADR-071.

## ADR-168 - Full behavioural parity for tool options

All remaining read-only tool-option chips were replaced with real native controls and wired into engine behaviour. Contiguous now threads into flood/region fills (Bg Erase and Colour Replace widen to whole-document matching because their per-dab core has no flood flag); Clone Aligned preserves the sample offset across dabs; Marquee Shape offers Rectangle/Single Row/Single Column; Pen Freeform collects a polyline selection; Brush Tip, Smooth, Airbrush, Pressure, second tip and second size feed dab generation (pressure uses Touch.force where reported and is documented as mouse-neutral); Dodge/Burn/Sponge/Focus modes are ComboBoxes routed into their option structs. No core crate changes were needed. Gates green: cargo check/fmt/clippy, CI 81 files / 826 tests, lockstep 1.18.14. Fresh unsigned Windows zip SHA256 84c64cd66f3fc414b342a413009d74540d0044244f67a2e5b56409c5b222a51c and Linux tarball SHA256 a3df35deea4a8d05e17cb42fa99a8f6fe3ebfad7fa0dcb187f8fdda3068f19f0; Linux binary starts in Docker and fails only on missing display. Counts unchanged: 87 app / 88 unit, 87/87 replay, 0.0 % (0/87), gate 88/88. Goal dismissed; macOS/signing deferred under ADR-071.

## ADR-169 - Layer readability, wrapped toolbar, filters and text performance

The Layers dock now sits in a dark frame with clearer row spacing, the top tool strip wraps instead of clipping, History has a right-side gutter, and the Filters dock offers a dropdown of all 30 engine filters plus an inline Amount. Text editing no longer rebuilds a font system and glyph cache on every frame: text_tool.rs keeps a shared TextEngine, main.rs caches the preview raster/texture by content, size, colour, alignment, font and wrap width, and the caret uses a single measure_text layout pass. The gradient unit test was repaired by setting both endpoint alphas to 100 so it checks colour interpolation independently of the default opacity. Full gates green: CI 81 files / 826 tests, cargo workspace tests 0, fmt 0, clippy 0, wasm engine smoke 0, conformance 79/79, and cargo test -p guazzo-app --bin guazzo 77 passed. Counts unchanged: 87 app / 88 unit cases, 87/87 replay, 0.0 % (0/87) fallback, scenario-rs gate 88/88. Final worktree re-verification: build 0, 87/87 replay at 0.0 % (0/87), lift 0 on the pure-Rust binary with all checks green and the original untouched. Goal dismissed; macOS and signing remain deferred under ADR-071.

## ADR-170 - Release folder refreshed from current source

D:/Downloads/Guazzo-v1.18.14 was replaced with the current 1.18.14 build. Windows: node scripts/build-desktop.mjs then cargo build --release in src-tauri produced Guazzo-v1.18.14.exe (SHA256 183f029e4a0522c94360a1b75c5b445b8fa95966e49b4bc7466a07d1bb158de5) and app-single.html (fe9b53cdd468033ec1fb5baf1fe5ec0af3a1a848bd99e105ac396071ed183b34); deterministic Guazzo-v1.18.14.zip is 3,128,525 bytes with SHA256 b260d402ac534e6ae82e15fa17c0ddb4a44746ccc7d8a0c903180bf433651856 and passes verifyArchive. Linux: cargo build -p guazzo-app --release in Docker rust:1.99-slim-bookworm produced Guazzo-1.18.14-linux-x86_64.tar.gz (8,401,621 bytes, SHA256 555f3ecbc9f377fb5f040f9bf340ee1d863743a435dc180fc28b2ef2a9b5b04d); the extracted native GUI binary is ELF and starts but exits on the expected missing WAYLAND/DISPLAY error. The destination folder now has 12 files (eight portable Windows files, the ZIP, ZIP checksum, Linux tarball and ARTIFACT-SHA256SUMS.txt); every checksum verifies, no Low integrity label remains on the exe or DLL, and CI is green at 81 files / 826 tests with version lockstep 1.18.14. Canonical release scripts stayed untouched because the tree is dirty; macOS and signing remain deferred under ADR-071.

## ADR-171 - Click-outside commit and click-again text editing

Canvas text now commits when the user clicks outside the editable box, either on another part of the canvas or on another UI widget. Clicking an existing text layer reopens the box at the stored recipe position, restores its font, colour, size and alignment, and places the caret at the end. The committed raster is stamped at the same centre as the on-canvas preview instead of the box origin, so reopened boxes line up with the visible glyphs. Full gates green: CI 81 files / 826 tests, cargo workspace tests 0, fmt 0, clippy 0, wasm engine smoke 0, conformance 79/79, and cargo test -p guazzo-app --bin guazzo 77 passed. Counts unchanged: 87 app / 88 unit cases, 87/87 replay, 0.0 % (0/87) fallback, scenario-rs gate 88/88. Goal remains dismissed; macOS and signing stay deferred under ADR-071.

## ADR-172 - Release folder refreshed with the native Windows build

Rebuilt D:/Downloads/Guazzo-v1.18.14 from current source after the text commit/reopen fix. Windows WebView2 exe SHA256 54a45fefd3af37b3a8dc28a8cba47aebf08ee169b9eb00d93c8d299705748a56, native Windows egui exe SHA256 5d13b01beecc20f6a69719dc15134dc2fd1a09faf5aa33ed1de908122273e6eb, app-single.html fe9b53cdd468033ec1fb5baf1fe5ec0af3a1a848bd99e105ac396071ed183b34, deterministic ZIP eefaa8260f17d23da38ac9fa9aec69f7b7f21f9010dccefe122c98477a958639, Linux tar 0d8d21e8138cc11f826879977d7cf334ef3446e2b97efabb498dde616573c623. README now points users to the native egui exe for the latest text-tool behaviour, and ARTIFACT-SHA256SUMS.txt covers it. Linux tar was rebuilt inside Docker so the binary keeps its executable bit; it starts and fails only on a missing display. Both SHA256SUMS.txt and ARTIFACT-SHA256SUMS.txt verify; the ZIP passes verifyArchive; CI is green at 81 files / 826 tests with lockstep 1.18.14. Counts unchanged: 87 app / 88 unit cases, 87/87 replay, 0.0 % (0/87) fallback, gate 88/88. Goal remains dismissed; macOS and signing remain deferred under ADR-071.

## ADR-173 - Distinct Layers card and single-line tool options

The Layers dock now wraps the whole panel in a dark card (rgb(14,16,20), 10x8 margin, grey border) and the layer rows sit in a second darker inset (rgb(11,13,17)) with 10px spacing. The tool options bar is now a single horizontally scrollable line with a persistent rightmost > button; clicking it expands the full wrapping control set and shows < to collapse. Tool option rendering moved into GuazzoApp::toolbar_controls and a toolbar_overflow state was added. Full gates green: CI 81 files / 826 tests, fmt 0, workspace tests 0, clippy 0, wasm engine smoke 0, conformance 79/79. Counts unchanged: 87 app / 88 unit cases, 87/87 replay, 0.0 % (0/87) fallback, scenario-rs gate 88/88. Goal remains dismissed; macOS and signing stay deferred under ADR-071.

Release folder D:/Downloads/Guazzo-v1.18.14 refreshed with these fixes: native Windows exe SHA256 c7b9152bef5b0d79e642af9b74c5f932d4691ccc32da1710bc04e594205948bc and Linux tar SHA256 c8e334e7d7b3370854715abadc0403a87d0287e0ad01ab5b6bc1fcd82f35008c. The WebView2 ZIP/manifest are unchanged (ZIP SHA256 eefaa8260f17d23da38ac9fa9aec69f7b7f21f9010dccefe122c98477a958639). Both ARTIFACT-SHA256SUMS.txt and SHA256SUMS.txt verify, the ZIP passes verifyArchive, and the Linux tar extracts and fails only on missing WAYLAND/DISPLAY.

## ADR-174 - Floating tool options and resizable dark Layers list

The toolbar no longer expands into three rows. Its rightmost toggle now opens a floating, resizable `Tool options` window anchored to the top-right; the main bar stays a single horizontally scrollable row and shows only a short label while the floating panel is open. The Layers dock is wrapped in `egui::Resize` (id `layers_dock_resize`, default 260 px high, minimum 200x120) so it can be dragged larger or smaller, and the fixed 240 px list cap was removed. The small layer-list box is now much darker (`rgb(6,7,10)`) while the surrounding panel is slightly lighter (`rgb(17,19,24)`), making the list clearly visible. Full gates green: CI 81 files / 826 tests, fmt 0, workspace tests 0, clippy 0, wasm smoke 0, conformance 79/79. Native Windows exe SHA256 6a4bdc83f48c0e711a10c71a479e1a444cd426297d75c4897f90c5464335e912; Linux tar SHA256 bdcb04edf1eb613f7eeda8c776c41b0b940108722b6aa4b363872fcbb1ba463f; WebView2 ZIP unchanged eefaa8260f17d23da38ac9fa9aec69f7b7f21f9010dccefe122c98477a958639. Counts unchanged: 87 app / 88 unit cases, 87/87 replay, 0.0 % (0/87), gate 88/88. Goal remains dismissed; macOS and signing deferred under ADR-071.

## ADR-175 - Toolbar scroll removed and floating options window movable

The user rejected both the horizontal scroll feel and a non-movable options window. The main tool strip no longer uses ScrollArea::horizontal; its controls render directly in a clipped single line and the rightmost toggle opens a floating Tool options window. That window is explicitly movable and resizable, so it can be dragged anywhere while the main bar stays one row. Full gates green: CI 81 files / 826 tests, fmt, workspace tests, clippy, wasm smoke, conformance 79/79. Counts unchanged: 87 app / 88 unit cases, 87/87 replay, 0.0 % (0/87) fallback, gate 88/88. Release refreshed at D:/Downloads/Guazzo-v1.18.14: native Windows exe SHA256 475ca1c150eb5b53f04fe662d001950b07d4dbec95f3033c824bf7f9a0df2c0a, Linux tar SHA256 e5646a2ccad7ca00eba126f548828619d523fd75028321afe425b4e3fcee712e, WebView2 ZIP unchanged SHA256 eefaa8260f17d23da38ac9fa9aec69f7b7f21f9010dccefe122c98477a958639. ARTIFACT-SHA256SUMS.txt verifies, ZIP verifyArchive passes, Linux tar has executable bit and fails only on missing WAYLAND/DISPLAY. macOS and signing remain deferred under ADR-071.

## ADR-176 - Phase 1A full transform core landed

Phase 1A of the Free Transform sprint added `rust/guazzo-core/src/full_transform.rs` with `FullTransformSpec`, `WarpSpec`, `SmartPlacement`, projective/skew/bounded-warp grid ops, `transform_layer_full`, `transform_selection` and `transform_smart_placement`. Existing `TransformSpec` callers are untouched. Five focused Rust tests pass and the core library has 368 tests. All main gates green: CI 81 files / 826 tests, cargo fmt 0, workspace tests 0, clippy 0, wasm engine smoke 0, conformance 79/79. Builder call: a new module was used instead of extending `TransformSpec` to protect existing callers; `SmartPlacement` is defined but not wired into `SmartSource` serialization until Phase 1C. No TS/WASM/scenario changes yet, so counts stay 87 app / 88 unit, 87/87 replay, 0.0 % (0/87), gate 88/88. Goal remains dismissed; macOS and signing deferred under ADR-071.

## ADR-177 - Phase 1B full transform oracle and recording

The WASM facade gained `full_transform` and `full_transform_selection` with a shared spec parser; `engine-scenario.ts` and `scripts/engine-cli.mjs` gained matching plain-JS transform helpers, and the gated `scenario-rs` port gained both arms. Three scenarios landed: `full-transform-tool` (skew + perspective), `full-transform-warp` (bounded grid warp) and `full-transform-selection` (selected-content transform). Selection parity initially diverged because the TS helper re-derived a tile-aligned bbox for the cut grid while Rust passed the explicit selection bbox; adding an explicit-bbox argument to `fullTransformGrid` and passing the selection bbox restored byte-identical TS/WASM transcripts. Counts are now 90 app cases / 91 unit cases, 90/90 replay, 0.0 % (0/90) fallback and scenario-rs gate 91/91 (2770 Rust lines for 20017 TS/JS lines, 0.1x). Full gates green: CI 81 files / 826 tests, fmt 0, workspace tests 0, clippy 0, wasm smoke 0, conformance 79/79. No native/UI artefact changed, so no release rebuild. Protected files remain untouched; goal remains dismissed; macOS and signing deferred under ADR-071.

## ADR-178 - Full Free Transform wired into the native UI

Phase 1C adds `Tool::Transform` to the egui app with a live keyed raster preview, transformed quad, corner/edge/rotate handles, reference dot and warp grid. The options bar exposes width/height scale, Keep Aspect, angle, skew X/Y, four perspective pulls, Warp toggle/grid/Bulge-Pinch-Wave/Reset, reference point and X/Y, Apply and Cancel. Pointer-up ends a handle drag; Enter or Apply commits one undo entry, Escape cancels. Selection-active transforms route through `transform_selection`; smart objects store a `SmartPlacement` matrix on core `Layer` and serialize it only when present. Smart rendering re-renders the untouched source at the current footprint and applies `transform_grid_full` to a temporary grid; repeated projective/rotated transforms are approximated because the footprint is axis-aligned, and that limit is documented. Six focused native tests cover commit/cancel, selection gating, reference point/Keep Aspect, smart placement and handle/warp math. Clippy findings in the new code were fixed at lines 4310/4452/4466/12849. Full gates green: CI 81 files / 826 tests, fmt 0, workspace tests 0, clippy 0, wasm engine smoke 0, conformance 79/79; scenario-rs gate 91/91 and app replay 90/90 original plus facade. Counts unchanged: 90 app / 91 unit cases, 0.0% (0/90) fallback. Protected TS files were not touched. Per the approved plan the release folder is refreshed only after Phase 6; no commits or pushes.

## ADR-179 - Native Layer mask workflow completed

The native app now has a Layer > Mask submenu: Add Mask from Selection, Apply/Bake Layer Mask and Delete Layer Mask. The from-selection path validates the selection before attaching a mask, so a failed call no longer leaves an empty mask. Apply/Bake calls core bake_layer_mask on an active pixel layer and pushes exactly one Apply Layer Mask undo entry; the layer row shows a MASK badge while the existing M delete button remains. Four focused tests cover selection reveal/hide, bake, undo and delete. Full gates green: CI 81 files / 826 tests, fmt 0, workspace tests 0, clippy 0, wasm engine smoke 0, conformance 79/79; scenario-rs gate 91/91; app record/replay/facade 90/90. Counts unchanged 90 app / 91 unit, 0.0 % (0/90). UI-only; no release rebuild. Goal dismissed; macOS and signing remain deferred under ADR-071.

## ADR-180 - Selection Brush paints selections in the native app

Phase 3 of the parity sprint adds `Tool::SelectionBrush` to the native egui app. A stroke captures Alt once for add/subtract, paints feathered alpha into a temporary SelectionMask using the shared Size/Hardness/Opacity/Flow state, and commits once on pointer-up via `push_selection_history("Selection Brush", before)`. Layer pixels are never written; Quick Mask keeps pointer precedence and the Selection Brush is inactive while it is on. Four focused Rust tests cover add, subtract, hardness feather and one-entry undo. Full gates green: CI 81 files / 826 tests, fmt, workspace tests, clippy, wasm smoke, conformance 79/79, scenario-rs gate 91/91, app replay 90/90 original and facade. Recording counts unchanged: 90 app / 91 unit cases, 0.0% (0/90) fallback. UI-only; protected files untouched; macOS and signing remain deferred under ADR-071.

## ADR-181 - Non-destructive filter stack in the native app

Phase 4 of the parity sprint adds `FilterRecipe` (stable id, clamped amount, enabled flag) to core `Layer` state and a shared `guazzo-core::filter_stack` dispatcher. The compositor applies enabled recipes to a temporary full-grid clone before layer effects, so stored pixels are untouched and preview is byte-identical to Bake Filters. `merge_down` refuses non-empty stacks; PSD export flattens filtered layers and reports the limit through `document_to_psd_with_notes` without changing the legacy signature. The native Filters dock gains Add to stack, enable, up/down, remove and Bake (one undo entry). Project JSON and autosave carry optional `filterStack` only when non-empty, keeping older transcripts unchanged. Focused tests: io round-trip, preview/bake identity, enable/reorder/remove composite, one-undo bake, PSD flatten note (core 371, app 92, format 22). Full gates green: CI 81 files / 826 tests, fmt, workspace tests, clippy, wasm smoke, conformance 79/79, scenario gate 91/91, app replay 90/90 original and facade. Counts unchanged: 90 app / 91 unit cases, 0.0% (0/90). No protected files were edited; no release refresh until Phase 6.

## ADR-182 - Histogram channels, live Info and Fill Layers

Phase 5 of the parity sprint adds per-channel RGB plus luma histogram bins and true black/white clip counts to the native Histogram dock, all in one bounded sampling pass over the shared composite. The Info dock now tracks pointer position, samples the colour under the pointer and reports selection extent, while keeping its canvas/layer/zoom/tool fields. A bounded New Fill Layer dialog creates editable Solid, Gradient and Pattern recipes through the existing core `add_fill_layer` with one undo entry. Four focused Rust tests cover histogram sampling, pointer tracking/clearing, fill-layer undo and recipe round-trip (bin tests 96 passed). Full gates green: CI 81 files / 826 tests, fmt, workspace tests, clippy, wasm smoke, conformance 79/79, scenario gate 91/91, app replay 90/90 original and facade. Counts unchanged: 90 app / 91 unit cases, 0.0% (0/90). No protected files were edited; no release refresh until Phase 6.

## ADR-183 - Parity sprint Phase 6 closeout and release refresh

Phase 6 closed the high-value core sprint. MAIN to linked worktree sync passed: front-door build 0, 90/90 cases at 0.0% (0/90) fallback, and `app lift` all checks green on the lifted pure-Rust binary. The unsigned 1.18.14 release folder was refreshed at `D:\Downloads\Guazzo-v1.18.14`: native Windows exe sha256 4a3042bd89b37226e1007487ea3f1d9c1d0a6909151c43d5493cd2c1b0a01668, Linux tar sha256 23c80e5cd8db1cd0130a916711b5c6c0b93ac3eeb19ec865f83fc8fc84eef440, WebView2 ZIP unchanged eefaa8260f17d23da38ac9fa9aec69f7b7f21f9010dccefe122c98477a958639, app-single.html unchanged fe9b53cdd468033ec1fb5baf1fe5ec0af3a1a848bd99e105ac396071ed183b34. Both checksum files verify, ZIP `verifyArchive` passed, Linux tar preserves executable bit and the binary starts but exits only on missing WAYLAND/DISPLAY. Recording counts unchanged: 90 app / 91 unit cases, 90/90 replay, 0.0% (0/90), gate 91/91. No commits or pushes; macOS bundle and signing remain deferred under ADR-071.

## ADR-184 - Awkward toolbar strip and layer rows tidied

The main tool strip no longer renders the full clipped control set. It now shows a compact, guaranteed-to-fit summary (Undo/Redo, All/None/Invert, current tool label, and contextual Edit Text / Apply Crop); the complete editable controls remain in the movable, resizable floating Tool options window. Layer rows now reserve 22 px height, the inner dark inset uses a 6 px horizontal margin, and FX/MASK/M badges are right-aligned with `allocate_space` so names have room. Focused checks and full gates green: CI 81 files / 826 tests, fmt, workspace tests, clippy, wasm smoke, conformance 79/79, scenario-rs gate 91/91, app replay 90/90 original and facade. Counts unchanged: 90 app / 91 unit, 0.0% (0/90). Release refreshed at 1.18.14: native Windows exe SHA256 684bb5591bed9a17d3074a9029cf2058d562e306bd87b88c02c621c8d949617c, Linux tar SHA256 c345cd30b583eea4184ee702247c9e47fab23f7e50607e035a5e8dcb790f9412, WebView2 ZIP unchanged eefaa8260f17d23da38ac9fa9aec69f7b7f21f9010dccefe122c98477a958639. All checksum files and ZIP verification pass; Linux tar is executable and fails only on missing display. macOS and signing remain deferred under ADR-071.

## ADR-185 - Bounded right dock and Layers resize

The native right dock can no longer be dragged across the window: `egui::SidePanel::right("panels")` now has max_width 380 px with 220 px min and 286 px default. The Layers `egui::Resize` is now width-locked to the available panel width and height-capped at 420 px, so it stays vertically resizable without overflowing horizontally. Layer-row badge alignment now allocates only horizontal spare space, preventing an oversized height spare from disturbing row layout. Full gates green: CI 81 files / 826 tests, fmt, workspace tests, clippy, wasm smoke, conformance 79/79, scenario-rs gate 91/91, app replay 90/90 original and facade. Counts unchanged: 90 app / 91 unit cases, 0.0 % (0/90) fallback. Synced MAIN to the linked worktree: front-door build 0, replay 90/90 at 0.0 % (0/90), and `app lift` 0 with all checks green on a lifted pure-Rust binary (604 generated files removed, original untouched). Release rebuilt from current source: native Windows exe SHA256 ffb7a2fb6054cd8c5e7d7fc67faf43043aa507d13691022f7efb66e5d49f9da9, Linux tar SHA256 cd156d7ee45f1bc541b1f8f7e109b7bfa81408d83af6408431b6a58bcfe81d83, WebView2 ZIP unchanged eefaa8260f17d23da38ac9fa9aec69f7b7f21f9010dccefe122c98477a958639. SHA256SUMS.txt PASS (7), ARTIFACT-SHA256SUMS.txt PASS (3), ZIP verifyArchive PASS, Linux tar executable with run failing only on missing WAYLAND/DISPLAY. macOS and signing remain deferred under ADR-071.

## ADR-186 - Layers inset uses spare height; tool options paged in the bar

Two native UI fixes in `rust/guazzo-app/src/main.rs`. First, the Layers dock spare height is now consumed by the dark layer-list inset instead of leaving an empty strip below the buttons; the inset reserves badge width so FX/MASK/M cannot clip at the right edge of the panel. Second, the floating Tool options window is gone: controls are back in the top control bar on two pages, with always-visible `<` and `>` buttons (disabled at the bounds) and `toolbar_page` reset to zero on tool change. Page 0 holds the primary controls for each tool; page 1 holds advanced brush/transform/retouch options and the `...` menu. No floating window, no duplicate widget IDs in a frame. Full gates green: CI 81 files / 826 tests, fmt 0, workspace tests 0, clippy 0, wasm smoke 0, conformance 79/79, scenario gate 91/91, app replay 90/90 original and facade, fallback 0.0% (0/90). Counts unchanged 90 app / 91 unit. Protected files untouched; no commits or pushes.

Final verification: worktree build 0, front-door replay 90/90 at 0.0% (0/90), `app lift` 0 with all checks green on a pure Rust binary. Release refreshed in `D:\Downloads\Guazzo-v1.18.14`: native Windows exe SHA256 a6dc7386dd15417580bf141ac64d9a0c2de7ce108378f1f494628203806ec7e5, Linux tar SHA256 e9f7f7a783030634c682e5531ae4a66bbd8eb5299e34ee5be77a12b7b4f7ba18, WebView2 ZIP unchanged eefaa8260f17d23da38ac9fa9aec69f7b7f21f9010dccefe122c98477a958639. `SHA256SUMS.txt` (7), `ARTIFACT-SHA256SUMS.txt` (3) and ZIP `verifyArchive` all PASS; Linux tar retains `-rwxr-xr-x` and the binary starts, failing only on missing WAYLAND/DISPLAY. Helpers and logs removed; no commits or pushes.

## ADR-187 - Layers height grip and right-dock clipping cleanup

The Layers panel no longer relies on a subtle `egui::Resize` corner. A new `layers_height` state (default 260 px, clamp 120-420 px) drives a fixed content rect, and a visible 10 px bottom grip with a ResizeVertical cursor and three painted lines lets the user drag the height directly. Spare height stays inside the dark layer-list inset. Right-edge clipping was fixed by truncating long History, Info and filter-stack labels, and by capping the Blend/Filter combo widths so they cannot force horizontal overflow. Full gates green: CI 81 files / 826 tests, fmt, workspace tests, clippy, wasm smoke, conformance 79/79, scenario gate 91/91, app replay 90/90 original and facade at 0.0% (0/90). Worktree front door 90/90 and lift all checks green on a pure Rust binary. Release rebuilt at `D:\Downloads\Guazzo-v1.18.14`: native Windows exe `3a28ccdd8857799a0132b3ab4c4617a71fd7984f8cd0b5838164dd74111a4345`, Linux tar `8062ab19fdc70efd8e504db4ba2277190f76c390d34eccc376bc9bdc18e9520e`, WebView2 ZIP unchanged `eefaa8260f17d23da38ac9fa9aec69f7b7f21f9010dccefe122c98477a958639`. Both checksum lists and ZIP verification pass; Linux tar executable bit preserved and binary starts but exits on missing display. Counts unchanged 90 app / 91 unit. No commits/pushes; macOS and signing remain deferred under ADR-071.

## ADR-188 - Toolbar nav cluster and Layers right gutter

The top toolbar now reserves a fixed 58 px right-hand navigation cluster: controls render in a child Ui clipped to `full.width() - 58`, then `<` and `>` are drawn right-to-left in the reserved strip, so the `...` menu can no longer overlap the page buttons. The Layers panel content rect is `(ui.available_width() - 12).max(200)`, leaving a visible right gutter so the panel edge no longer clips at the dock boundary. Focused checks and full gates green: CI 81 files / 826 tests, fmt 0, workspace tests 0, clippy 0, wasm smoke 0, conformance 79/79, scenario gate 91/91, app replay 90/90 original and facade at 0.0% (0/90). Worktree build 0, front-door replay 90/90 and lift all checks green on a pure Rust binary. Release rebuilt at `D:\Downloads\Guazzo-v1.18.14`: native Windows exe `4b4db049053518c1415b1631695ea6045680ca982f3db6c009444732867556e0`, Linux tar `b6ac8b3fdfdacf935b3b30ea6a4c9312aaff4fa0eb5e8c30ecc1fcd781ed36e4`, WebView2 ZIP unchanged `eefaa8260f17d23da38ac9fa9aec69f7b7f21f9010dccefe122c98477a958639`. Both checksum lists and ZIP verification pass; Linux tar executable bit preserved and the binary starts but exits because no display is set. Counts unchanged 90 app / 91 unit. No commits/pushes; macOS and signing remain deferred under ADR-071.

## ADR-189 - Stable toolbar pager and Layers width

The top toolbar now uses explicit non-overlapping rects: a rightmost 58px navigation cluster for the always-visible < and > page buttons, and a controls rect for the active page; the ... menu can no longer overlap the pager. The Layers panel keeps a persistent layers_width clamped to the dock width minus a 12px gutter, with a 6px right-edge drag grip for width and a separate bottom grip for height, so it no longer snaps back to full width. Full gates green: CI 81 files / 826 tests, fmt 0, workspace tests 0, clippy 0, wasm smoke 0, conformance 79/79; scenario-rs gate 91/91; app replay 90/90 original and facade; worktree replay 90/90 at 0.0% (0/90) and lift all checks green on the pure Rust binary. Unsigned 1.18.14 release refreshed: Windows native exe bd76027a9b019612e5fc3f4dd0c4217dba38735369b2a84ec39c7682845546cd, Linux tar fa26c6fe9a0bd13d3e1191671badf33f0da5719b01011edea9ca5a03053beca9, WebView2 ZIP unchanged eefaa8260f17d23da38ac9fa9aec69f7b7f21f9010dccefe122c98477a958639. Counts unchanged 90 app / 91 unit, 90/90 replay, 0.0% (0/90), gate 91/91. Goal remains dismissed; macOS and signing deferred under ADR-071.

## ADR-190 - Toolbar cleanup and Layers gutter

The top control bar no longer carries the redundant ... menu; every command it held already exists in the top menus. The nav cluster renders < then > so the pair reads naturally, and the Layers panel now paints its content inside a body rect inset 16px on the right, leaving a visible gutter. The width grip stays outside the dark list inset and the bottom height grip uses the body width, so neither grip overlaps the M badges. Full gates, scenario/app replay and worktree lift green; release refreshed with native Windows exe e4dda13aa0d6a1e79a97e0ebef9a2b13c374e577893278dc510a50b80fa5bedc, Linux tar 728f0554a69bf7943a08ffa398bffacd2f3b7d1fde8b17dd938a8a64c6c7badb, WebView2 ZIP unchanged eefaa8260f17d23da38ac9fa9aec69f7b7f21f9010dccefe122c98477a958639. Counts unchanged 90 app / 91 unit.

## ADR-191 - Toolbar controls cannot draw under the pager

The nav cluster widened from 58px to 64px. The controls slice is now a child Ui with an explicit max rect and clip rect, so a long slider or label wraps and clips inside its own area instead of drawing under < or >. Full gates green: CI 81 files / 826 tests, fmt, workspace tests, clippy, wasm smoke and conformance 79/79. Release refreshed with native Windows exe 426271302fc796dc496ef3807a7d776df366458fd7135f98be469820ede308b0, Linux tar 09af79eb3ceacb8c73ea012eb8002752fc4a9ee881cadef14dd13e8d3eca9112, WebView2 ZIP unchanged eefaa8260f17d23da38ac9fa9aec69f7b7f21f9010dccefe122c98477a958639. Counts unchanged 90 app / 91 unit.

## ADR-192 - Tighter tool rail

The left tool rail no longer leaves dead space. Expanded width is 70 px (was 104) and compact width is 40 px (was 52); item spacing is 2x2 and the top spacer is 2 px. Tool buttons stay 26x26. Focused cargo check/test/fmt and full MAIN gates passed: CI 81 files / 826 tests, workspace tests, clippy, wasm smoke, conformance 79/79. Release refreshed: native Windows exe SHA256 986b7b9b871dad68d4fc137841285c883152c7550a060ce0dc669d55ca0f1e97, Linux tar 2c303a927579a5f64dd704d2a0881af3061887a0da6229309dbf8c87035c9f36, WebView2 ZIP unchanged eefaa8260f17d23da38ac9fa9aec69f7b7f21f9010dccefe122c98477a958639. SHA256SUMS.txt 7 PASS, ARTIFACT-SHA256SUMS.txt 3 PASS, verifyArchive PASS. No commits/pushes; macOS/signing deferred under ADR-071.

## ADR-193 - Fast strokes follow every pointer event

Fast strokes no longer join frame samples with a straight chord. The native paint path now collects every `egui::Event::PointerMoved` position for the frame (deduped), appends the current pointer position, and feeds each sample through `paint_segment`. The segment uses Catmull-Rom interpolation with `paint_prev` as the leading control point, stores `paint_prev = Some(from)`, and resets it on the first dab of a stroke. Focused app tests 96 passed; full MAIN gates green: CI 81 files / 826 tests, fmt, workspace tests, clippy, wasm smoke, conformance 79/79; scenario 91/91; app replay 90/90 original and facade. No commits/pushes; macOS/signing deferred under ADR-071.

## ADR-194 - Layer thumbnails, row selection and stable badges

Layer thumbnails are now canvas-aspect previews of each layer instead of a centre-pixel swatch. `layer_thumb_cache` keys a texture by a sampled grid hash plus document size, so the thumbnail updates when pixels change without rescanning every frame; `thumbnail_rgba` fits the canvas aspect inside the row box. Clicking anywhere on a layer row now selects that layer (the previous handler only ran from the M button), long names are truncated to 21 characters plus an ellipsis, and every M button uses a fixed 24x22 size so it keeps the same vertical space. Focused tests 96 passed; full MAIN gates green: CI 81 files / 826 tests, fmt, workspace tests, clippy, wasm smoke, conformance 79/79; scenario 91/91; app replay 90/90 original and facade. Release refreshed: native Windows exe SHA256 `cf570e11fd9b7eae74d8a56d364564ad853fac4c5dd43d3917a2823d6fdf883f`, Linux tar `299f887c9e9229324877deebeb3654f4e807749b257d030015df7c29df2d4192`, WebView2 ZIP unchanged `eefaa8260f17d23da38ac9fa9aec69f7b7f21f9010dccefe122c98477a958639`. SHA256SUMS.txt 7 PASS, ARTIFACT-SHA256SUMS.txt 3 PASS, verifyArchive PASS; Linux tar is `-rwxr-xr-x` and starts, exiting only because no display is set. Worktree `app lift` remains blocked by the scenario-rs pkg exporting blend-rs functions instead of `runScenario`; this does not affect the shipped binary. No commits/pushes; macOS/signing deferred under ADR-071.

## ADR-195 - Layer mask buttons share one right-aligned column

The Layers row badges now reserve a fixed 90 px right-hand column and lay out the M button first in a right-to-left child UI, so the mask button is always rightmost and aligned across rows with and without FX/MASK labels. M keeps its 24x22 hit target and still toggles or deletes the mask; FX and MASK sit to its left. Focused checks: cargo check 0, cargo test 0 (96 passed), fmt 0. Full gates green: CI 81 files / 826 tests, fmt 0, workspace tests 0, clippy 0, wasm smoke 0, conformance 79/79. Release: native Windows exe 885d2b05ae7180102b1cf2c54931de63575058ebc809c9e288661848db771d41, Linux tar b68437c89aad9208b1e169f90afdda4ebadef1834258706ad93548e14c701e68, WebView2 ZIP unchanged eefaa8260f17d23da38ac9fa9aec69f7b7f21f9010dccefe122c98477a958639. SHA256SUMS.txt 7 PASS, ARTIFACT-SHA256SUMS.txt 3 PASS, verifyArchive PASS, Linux tar executable and fails only on missing display. Counts unchanged 90 app / 91 unit. No commits or pushes.

## ADR-196 - Native Brush Settings panel and core brush dynamics

The native Brush/Eraser/Pencil path now exposes a Photoshop-style Brush Settings dock backed by `guazzo_core::brushsettings`. The panel covers Brush Tip Shape, Shape Dynamics, Scattering, Texture, Dual Brush, Color Dynamics, Transfer, Brush Pose, Noise, Wet Edges and Smoothing. Tip size, hardness, spacing, angle and roundness are functional; shape/scatter/texture/dual/colour/transfer/pose dynamics are wired into `stamp_dab` through the existing `BrushSettings` and `dab_variation` model. Chalk/Spray/Square disable angle/roundness, and Pencil disables texture/noise/wet edges with explanatory tooltips. Build-up, Protect Texture and colour-per-tip are deliberately omitted rather than shown as fake controls.

Defaults preserve prior output: all new dynamics are off, spacing stays 25% (Pencil 12%). `GrainSpec.data` is now a borrowed static slice so per-stroke grain setup does not allocate. Tests: 99 app-bin tests and 373 core tests pass; full gates green (CI 81 files / 826 tests, fmt, workspace tests, clippy, wasm smoke, conformance 79/79); scenario gate 91/91 and app replay 90/90 original + facade. Release: native Windows exe `ffc4906ef71fb671f9f050d0d35bd7960ffe8aa8a7ed7240d7b5e0ee43610566`, Linux tar `ab78a6a21fcdd7401c0550cf83f863adce517ae99600b82659afd6cef3b8a59c`, WebView2 ZIP unchanged `eefaa8260f17d23da38ac9fa9aec69f7b7f21f9010dccefe122c98477a958639`. No commits or pushes; macOS/signing deferred under ADR-071.

## ADR-197 - Reorderable dock panels and Brush Settings popup

The native right dock is now reorderable: a PanelKind list drives the order, each CollapsingState header has a right-aligned drag handle, and a blue insertion line marks the drop slot before the order is committed on release. Shared composite and pointer readouts stay outside the panel loop. A Brush Settings button now sits after All/None/Invert and the tool label; it opens a movable, resizable window with the existing brush controls plus a 300x64 wavy-stroke preview built through the same DabBase/DabOptions/stamp_dab pipeline as painting. The preview key includes the resolved BrushSettings, both tip kinds, foreground/background colours, opacity and flow; the dock Brush section is gated while the popup is open to avoid duplicate widget IDs. Three tests cover default order/move, popup open state and preview-key changes; app tests 102 passed. Full gates green: CI 81 files / 826 tests, fmt, workspace tests, clippy, wasm smoke, conformance 79/79; scenario 91/91; app replay 90/90 original and facade. Release: native Windows exe 9a28e899f40e9343db9193ba5ed274769fabd16e351758c1d69da0b59dff28dc, Linux tar 74911593cbad9f339e9a811c26c893bced830bcf8a3e8f8ba47e9c3af74b88c7, WebView2 ZIP unchanged eefaa8260f17d23da38ac9fa9aec69f7b7f21f9010dccefe122c98477a958639. SHA256SUMS 7/7, ARTIFACT 3/3 and verifyArchive pass; Linux tar is executable and starts, failing only because no WAYLAND/DISPLAY is set. Counts unchanged 90 app / 91 unit.

## ADR-198 - Toolbar BS compact button, no Layers width grip, dock headers click or drag

The Brush Settings entry in the toolbar is now a compact `BS` button so page 0 stays a single row. The Layers panel width grip was removed; the panel uses a fixed available width minus a 12 px gutter, and only its height remains resizable. Right-dock headers now use the header text itself: click toggles the panel, press-and-drag reorders it with the existing insertion line, and the hover cursor is the normal arrow instead of an I-beam. Focused checks: cargo check 0, cargo test 0 (102 passed), fmt 0. Full gates green: CI 81 files / 826 tests, fmt, workspace tests, clippy, wasm smoke, conformance 79/79; scenario-rs gate 91/91; app replay 90/90 original and facade. Release: native Windows exe 63ce9339c1a7defd7bead3fbec4e716ceb2d3db48a363fc3c08e76eb0389dbf3, Linux tar 65821261a0305431189cabcb43af860e2f55af9edee90c98a45a61290273655f, WebView2 ZIP unchanged eefaa8260f17d23da38ac9fa9aec69f7b7f21f9010dccefe122c98477a958639. SHA256SUMS 7/7, ARTIFACT 3/3 and verifyArchive pass; Linux tar is executable and fails only because no WAYLAND/DISPLAY is set. Counts unchanged 90 app / 91 unit. No commits or pushes; macOS/signing deferred under ADR-071.

## ADR-199 - Non-wrapping toolbar row and shrinkable Layers dock

The top control bar now uses a single non-wrapping `ui.horizontal` inside the clipped controls rect, and the Brush Settings text button moved to page 1, so page 0 stays one row. The right dock minimum width is 200 px; the Layers panel width can shrink to 180 px and its footer buttons wrap, so resizing the dock no longer forces the Layers panel back to its previous width. Release hashes: native Windows `7c0a94a93483df5a35b1dbd84497d8c237c0267b9b361f8d884e4319cbc85840`, Linux tar `6f70975bab80e8dffbbc8dcda1a92e4cde8211edd589a20815ad3d328691198d`, WebView2 ZIP unchanged `eefaa8260f17d23da38ac9fa9aec69f7b7f21f9010dccefe122c98477a958639`. Gates green: CI 81 files / 826 tests, fmt, workspace tests, clippy, wasm smoke, conformance 79/79. Checksums 7/7 and 3/3, ZIP verifyArchive PASS, Linux tar `-rwxr-xr-x`. No commits/pushes.

## ADR-200 - Brush Settings beside Brush and dock-width-following Layers

The Brush Settings button sits beside the active tool label on page 0, and brush Flow moves to page 1 so the row stays one line. The right dock ScrollArea now disables width auto-shrink, so the Layers panel follows the dock width instead of snapping back to its previous width. Release hashes: native Windows `075dac162adda4e79069e2c7fdc47572fa97c65cb1e0aba865067f41c60fa989`, Linux tar `97b3b4051c831a7d70993d0dd0ecc569ed83fa992facfeec09d0ffe8c134fd2a`, WebView2 ZIP unchanged `eefaa8260f17d23da38ac9fa9aec69f7b7f21f9010dccefe122c98477a958639`. Gates green: CI 81 files / 826 tests, fmt, workspace tests, clippy. Checksums 7/7 and 3/3, ZIP verifyArchive PASS, Linux tar `-rwxr-xr-x`. No commits/pushes.

## ADR-201 - Stable right-dock width during resize

Root cause of the recurring snap-back: `SidePanel::right` re-authors its stored width from the content rect, and the right-dock `ScrollArea::vertical().auto_shrink([false,false])` expanded to fit any child wider than the dock. Each frame the panel grew by the trailing item spacing, so narrowing it walked back out. The dock now uses `ScrollArea::both()` with `auto_shrink([false,false])`; wide children scroll instead of resizing the panel. The explorer measured the dock stable at 286, 376 after dragging out, and 256 after dragging in. Hashes: native Windows `61fb8511c42e83d6ac63671b8d8040b8b009c88c574981b25ac2d33a83c39438`, Linux tar `585976e7a99bf7e7ab9458eddcaa190f28ea83d88405ea82c16ca8acecf3df9c`, WebView2 ZIP unchanged `eefaa8260f17d23da38ac9fa9aec69f7b7f21f9010dccefe122c98477a958639`. Gates green; checksums 7/7 and 3/3; ZIP verifyArchive PASS; Linux tar executable and exits only on missing display.

## ADR-202 - Canvas text editor rebuilt around one TextSession

The native text tool is now one canvas editor instead of three competing editors. A single `TextSession` owns the box, angle, point-vs-paragraph mode, editable text, base style and original recipe snapshot. A transparent multiline `egui::TextEdit` overlay owns focus, caret, selection, clipboard, undo and IME; Enter commits, Shift+Enter inserts a newline, Escape cancels. All document-level shortcuts are gated while text is being edited, so typing `q`, Delete or Ctrl+Z no longer fires Quick Mask, erase or undo. The layer being edited is hidden from the composite while the session is live, removing ghosted double text. Reopening rebuilds the full text from every run instead of only the first; unchanged commits preserve the original runs, while edited rich text flattens to the base style with the limit documented. Point text stores no wrap, paragraph text stores its box width, angle is preserved on commit, and rotated handles are hit-tested in box space. A final focus-reclaim guard remembers the previous focused widget so Escape from the font field leaves the session alive. Six focused canvas tests plus the app suite pass (108 tests). Full gates green: CI 81 files / 826 tests, fmt, workspace tests, clippy, wasm smoke, conformance 79/79; scenario gate 91/91; app replay 90/90 original and facade; worktree/lift 90/90 at 0.0% (0/90) on the pure Rust binary. Release: native Windows exe `229c15683386cb6aa166d796f75ed51251c5d23d51e703d4138e9069e57765ca`, Linux tar `35171310d66e842444d95b71c5ea80d3a036f7c52daf6a8bedebbc46e422c45e`, WebView2 ZIP unchanged `eefaa8260f17d23da38ac9fa9aec69f7b7f21f9010dccefe122c98477a958639`. SHA256SUMS 7/7, ARTIFACT 3/3, verifyArchive PASS; Linux tar `-rwxr-xr-x` and exits only on missing WAYLAND/DISPLAY. Counts unchanged 90 app / 91 unit. No commits or pushes; macOS/signing deferred under ADR-071.

## ADR-203 - Canvas text font parity, explicit newlines and rotated live preview

Text editing now matches the committed raster and keeps explicit lines. Three root causes were fixed. `rasterize_runs` built a multi-line string but passed only span slices to cosmic-text, so line separators were silently dropped; it now emits the text between spans, restoring every `
` and blank line. The overlay layouter hardcoded egui Proportional while commit used the session family; `text_tool::font_data` extracts the platform face and the app registers it once through `Context::add_font`, then lays the overlay out with `FontFamily::Name`, falling back to Proportional when bytes are unavailable. The overlay is axis-aligned, so a non-zero angle now hides the TextEdit text/caret/selection while the TextEdit still owns typing, IME and clipboard; the visible text is a textured mesh from the same `rasterize_runs` input as commit, rotated about the box centre, with a hand-drawn caret from `text_tool::caret_position`. Angle zero keeps the previous visible overlay.

Six focused tests cover font registration, explicit and CRLF newlines, rotated preview key, preview/commit raster identity and caret progression; `cargo test -p guazzo-app --bin guazzo` = 114 passed. Full gates green: CI 81 files / 826 tests, fmt, workspace tests, clippy, wasm smoke, conformance 79/79; scenario gate 91/91; app replay 90/90 original and facade. Counts unchanged 90 app / 91 unit, 0.0% (0/90). Release at `D:\Downloads\Guazzo-v1.18.14`: native Windows exe 649fcfa344a687902538052ba82ca2bd6fe55152f697ee39be5f208bfa777b15, Linux tar beb214616c665d523f20966d120b2e44a5f8b8d4286f6b1c0e19d60059282a1f, WebView2 ZIP unchanged eefaa8260f17d23da38ac9fa9aec69f7b7f21f9010dccefe122c98477a958639. SHA256SUMS and ARTIFACT lists verify, ZIP verifyArchive passes, Linux tar is executable and exits only on missing WAYLAND/DISPLAY. Known limits: egui cannot synthesize a bold face for live preview, and rotated selection highlight/click-to-caret remain approximated while typing, selection and IME work.

## ADR-204 - Text tool first-frame font crash fixed

Opening the canvas text tool crashed because `overlay_font_family` registered the session font with `Context::add_font` and then returned `FontFamily::Name` in the same frame. egui binds new fonts on the next pass, so the overlay layouter asked epaint for an unbound family and hit the `FontFamily::Name(...) is not bound to any fonts` panic. The helper now returns `Proportional` on the registering frame and the named family only once it is bound; `font_data` also returns the face index and `FontData.index` is set so TTC/collection faces resolve correctly. A real-frame regression test lays out text in the registering frame and in the next frame, and mutation-checking the old return reproduces the panic. Focused app tests: 114 passed. Full gates: CI 81 files / 826 tests, fmt, workspace tests, clippy, wasm smoke and conformance 79/79; scenario gate 91/91; app replay 90/90 original and facade; worktree replay 90/90 at 0.0% (0/90) and lift clean. Release: native Windows exe 043e95c3716818918be3b323352c3e48988f090143099727c6d34516d3edd3b6, Linux tar 1dcd89da1861e69a96c61f9304c151ede606ff975cd1b1c27721dbac8236e758, WebView2 ZIP unchanged eefaa8260f17d23da38ac9fa9aec69f7b7f21f9010dccefe122c98477a958639; SHA256SUMS 7/7, ARTIFACT 3/3, ZIP verifyArchive PASS, Linux tar executable and exits only on missing WAYLAND/DISPLAY. Bold live preview and rotated selection highlighting remain documented limits.

## ADR-205 - Text toolbar font dropdown

The native Text tool toolbar font control is now a scrollable ComboBox over text_tool::font_families() instead of a free-text field. The selected family writes straight to self.text.font; the Text Tool dialog and Text Runs editor already used the same dropdown. This removes the old font text field from shortcut registration; the note editor remains the only registered caret field in the shortcut-gating test. Focused checks: fmt 0, cargo check 0, app bin tests 0 (114 passed). Full gates green: CI 81 files / 826 tests, fmt, workspace tests, clippy, wasm smoke, conformance 79/79; scenario gate 91/91; app replay 90/90 original and facade. Counts unchanged: 90 app / 91 unit, 0.0% (0/90). Release hashes: native Windows ec01d5d9c4ed071c1f5a02429d5fed9c46c86f43c7b67ab4aa7936c6e6a5295a, Linux tar 5d7478ab1cf8acff66e96c56ee5c0b7cb1ea14e2ecdd4d3a9d4acb2dc947de4d, WebView2 ZIP unchanged eefaa8260f17d23da38ac9fa9aec69f7b7f21f9010dccefe122c98477a958639. SHA256SUMS 7/7, ARTIFACT 3/3, verifyArchive PASS, Linux tar executable and exits only on missing WAYLAND/DISPLAY. No commits or pushes; macOS and signing remain deferred under ADR-071.
