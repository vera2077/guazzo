# Guazzo Rust — handoff

## Ongoing goal (recorded 2026-11-24)

The user has given explicit go-ahead to treat this objective as ongoing and to
continue checkpoint by checkpoint without re-asking each time. The active goal
ID is `goal-f90af0a9-fe43-44d3-98a5-b7d67ccc8ea3`. No `/goal` tool is exposed to
this agent session, so this file is the authoritative record of the ongoing
goal; if a goal tool becomes available, mirror the same ID there.

Scope: finish the Rust rewrite under `app/`. Put the Rust/WASM engine behind the
browser UI while the original TypeScript engine stays a runnable fallback, then
finish whole-app recording/replay/lift, per-character text + IME, PSD vector
shape round-trip, and verified Windows/macOS/Linux packaging.

Exit criteria: the browser UI runs on the Rust engine with the TS fallback
intact; whole-app recording covers painting, the tool system, browser UI and
the project/PSD writers; gated units stay at 0 % front-door fallback; text
spans/IME and PSD vector shapes round-trip; all three platforms have verified
bundles and signing. Do not mark the goal complete until those are done.

Current checkpoint: ADR-044/045/046/047/048/049/050/051/052/053/054/055/056/057/058 harness, project-JSON
round-trip, ADR-049 browser dab route, ADR-051 canonical text spans, ADR-052 native range restyle, ADR-053 IME commit guard, ADR-054 Image Size resize, ADR-055 PSD vector-mask write path and ADR-056 rect-selection Delete, ADR-057 PSD vector read-back, ADR-058 PSD writer recording, ADR-059 browser rect-selection Delete route, ADR-060 Paint Bucket recording, ADR-061 Magic Wand selection, ADR-062 gradient fills and ADR-063 elliptical marquee, plus ADR-064 polygon lasso, ADR-065 browser Paint Bucket route, ADR-066 browser Gradient tool route and ADR-067 Shape tool browser route, ADR-068 Edit > Fill browser route and ADR-069 Move tool browser route, ADR-070 Refine Selection recording and ADR-072 Perspective Crop recording ADR-073 Merge Down, ADR-074 browser Magic Wand route and ADR-075 browser Rectangular Marquee route and ADR-076 browser Elliptical Marquee route and ADR-077 browser lasso/polygon route and ADR-078 Colour Replacement recording and browser route and ADR-080 browser Red Eye route and ADR-081 browser Dodge / Burn route, ADR-082 browser Sponge route and ADR-083 browser Focus route, ADR-084 browser Smudge route and ADR-085 browser Clone Stamp route and ADR-086 browser Patch tool route and ADR-087 browser Spot Healing route and ADR-088 browser Pattern Stamp route and ADR-089 browser Pencil route and ADR-090 browser Contract Selection route and ADR-091 browser Grow Selection route and ADR-092 browser Expand Selection route and ADR-093 browser Feather Selection route and ADR-094 browser Smooth Selection route and ADR-095 browser Border Selection route and ADR-096 browser Similar Selection route and ADR-097 browser Colour Range route and ADR-098 browser Inverse route and ADR-099 browser Magnetic Lasso route and ADR-100 Free Transform recording and ADR-101 Box Blur recording, ADR-102 Median Filter recording and ADR-103 Dust & Scratches recording and ADR-104 Solarize recording and ADR-105 Offset filter recording and ADR-106 Minimum / Maximum filter recording and ADR... (line truncated to 2000 chars)

## Read this first (session end, 2026-11-24)

**Objective.** `goal-f90af0a9-fe43-44d3-98a5-b7d67ccc8ea3` is still active. Finish the
Rust rewrite under `app/`: put the Rust/WASM engine behind the browser UI, keep the
original TypeScript engine as a working fallback, then finish whole-app
recording/replay/lift, per-character text + IME, PSD vector shapes, and verified
Windows/macOS/Linux packaging. Do not mark the goal complete until those are done.

**Verified state.** `cargo test --workspace` = **723** (ag-psd 257, blend 3, app 77, core 363,
format 21, scenario 1, wasm 0, plus 1 doctest); clippy and fmt clean. `node scripts/ci.mjs` = **81 files / 826 tests**,
115/115 pins, UI smoke, version lockstep 1.18.14, deterministic build. The
Windows ZIP is `dist/Guazzo-1.18.14-windows-x64.zip` and the Linux tarball is
`dist/Guazzo-1.18.14-linux-x86_64.tar.gz`; browser and native versions agree.

**Whole-app recording harness (ADR-044/045/046/047/048/049/050/054/055/056/058/060/061/062/063/064/067/078/079/080/081/082/083/084/085/086/087/088/089/090/091/092/093/094/095/096/097/098/099/100/101/102/103/104/105/106/107/108/109/110/111/112/113/114/115/116/117/118/119/120/121/122/123/124/125/126/127/128/129/130/131/132/133/134/135/136/137/138/139/140/141/142/143/144/145/146/147/148/149/150/151/152/153/154/155/156/157/158/159/160/161/162/163/164/165/166/167/168/169/170/171/172/173/174/175/176/177/178/179/180/181/182/183/184/185/186/187/188/189/190/191/192/193/194/195/196/197/198/199/200/201/202/203/204/205).
`scripts/engine-cli.mjs` and `engine-scenario.ts` drive scenarios through the
TypeScript oracle and the Rust facade, printing canonical per-step lines with
composite SHA-256, layer metadata and history. Eighty-seven recorded cases in
`rust/app-cases/` replay 90/90 against the original, the WASM facade and the
front door; `geometry-and-trim` covers rotate/flip/canvas/crop/trim,
`paint-and-erase` covers brush dabs and eraser with undo/redo, and
`project-roundtrip` covers `save`/`load` of the native project JSON with
history resets, `image-resize` covers Image Size, `bucket-fill` covers the Paint Bucket tool, `magic-wand-delete` covers Magic Wand with an antialiased fringe, `gradient-fill` covers a linear gradient, `ellipse-delete` covers the elliptical marquee, `polygon-delete` covers a four-point lasso selection with erase/undo, `colour-replace` covers the Colour Replacement brush with undo, `red-eye` covers the Red Eye retouch brush with undo, `dodge-burn` covers the Dodge / Burn brush with undo, `sponge-tool` covers the Sponge brush with undo, and `focus-tool` covers the Blur / Sharpen focus brush with undo, `smudge-tool` covers the Smudge brush with undo, `clone-stamp` covers the Clone Stamp brush with undo, `patch-tool` covers the Patch tool with undo, `spot-heal` covers Spot Healing with undo, `pattern-stamp` covers the Pattern Stamp with undo, `pencil-tool` covers the Pencil with undo, `selection-contract` covers Contract Selection with Delete/undo, `selection-grow` covers Grow Selection with Delete/undo, `selection-expand` covers Expand Selection with Delete/undo, `selection-feather` covers Feather Selection with Delete/undo, `selection-smooth` covers Smooth Selection with Delete/undo, `text-spans` covers text span metadata through save/load with undo, `quick-mask-dab` covers Quick Mask painting with undo, `selection-border` covers Border Selection with Delete/undo, `selection-similar` covers Similar Selection with Delete/undo, `selection-colour-range` covers Colour Range with Delete/undo, `simple-adjustments` covers Brightness, Contrast, Saturation and Hue with undo, `quick-select` covers Quick Selection add/subtract with Delete/undo, `selection-invert` covers Inverse Selection with Delete/undo, `magnetic-lasso` covers Magnetic Lasso snapping with Delete/undo, `transform-tool` covers Free Transform with undo, `box-blur` covers Box Blur with undo, `median-filter` covers Median Filter with undo, `dust-scratches` covers Dust & Scratches with undo, `solarize-filter` covers... (line truncated to 2000 chars)
`select_rect` + Delete-under-selection with undo. `blend-rs` (3326/3326) and `scenario-rs` (91/91) are gated and
wired to the `blend` and `scenario` commands; their kill switches remain. The
driver found and fixed a `duplicate_layer` name parity bug and adapts
`fill_rect` by repeating the RGBA colour; a stale `test-engine.cjs`
duplicate-name expectation was also fixed. `Engine::dab` was added to the WASM
facade so painting replays with a `Paint` history label. The WASM `save` path
recreates the Engine so its history resets like the TS MirrorHistory. In the
linked worktree, where the fallback log is writable, front-door replay reports
**0.0 % fallback (0/90)** and `app lift` passes all checks on a lifted copy. The
main checkout keeps units/kill switches so the original TypeScript engine stays
runnable. The rewrite goal is still open.

Sandbox note: from the main checkout, a front-door `app replay` reports
`fallback rate: not reported by this build` because the write policy blocks the
binary from writing `rust-anything`'s fallback log into its fresh temp dir; the
0.0 % figure (0/90) was measured in a linked worktree under the approved temp
root. Record, original replay, facade replay and front-door replay still pass
90/90 in the main checkout.

**Newest completed command: Trim.** Trim now runs through Rust in the browser and
falls back to TypeScript. The browser proof on `index.html?engine=wasm` was:
white 1024×768 doc → Trim shows `Nothing to trim` (0/0 history); one brush stroke
(1/1); Trim crops to 98×61 with `Trim with the Rust engine` (2/2); Ctrl+Z restores
1024×768 and History 1/2. Both `guazzo_wasm.js` and `guazzo_wasm_bg.wasm` were
loaded and no fallback notice appeared. Core entry:
`imageops::trim_document`; WASM `Engine::trim`; adapter `trimWithWasm`; browser
`trimDoc` in `src/main.ts`.

**The browser bridge is still narrow, but painting has a Rust path.** Rust now
handles Export As, Flatten, Merge Down, Duplicate/Add/Delete Layer,
visibility/lock, layer blend, group authoring, raise/lower, Image rotate/flip,
Image/Canvas Size, Trim, hard brush/eraser dabs (ADR-049) and hard rect-selection
Delete (ADR-059), unmasked Paint Bucket fills (ADR-065), unmasked Gradient
fills (ADR-066), unmasked shapes, Edit > Fill, Move nudges, Magic Wand selections (ADR-074) and fresh Rectangular Marquee selections
(ADR-075) and fresh Elliptical Marquee selections (ADR-076), plus fresh Lasso/Polygonal Lasso/Pen selections (ADR-077), and unmasked Red Eye retouch strokes (ADR-080). Soft brushes, textures, masked/clipped strokes,
masked fills, the rest of the tool system, most edit
commands and the project/PSD writer remain the original engine. Every routed
command falls back on error or when `engine=wasm` is absent.
**Workspace at stop.** Uncommitted under `app/`:
`scripts/pins.mjs`, `scripts/ui-smoke.mjs`, `src/engine/tests/move.test.ts`,
`src/engine/transform.ts`, `src/main.ts`, `src/ui/layerspanel.ts`,
`src/ui/tabs.ts`, `src/ui/tests/layerspanel-tree.test.ts` (8 tracked files,
+403/−68). Untracked: `rust/` and `src/engine/wasm.ts`. Temporary
`.trim-cdp.mjs`, `.trim-probe.mjs`, `.edge-trim` and proof jobs were removed.
Do not overwrite the user's earlier uncommitted edits; see the constraints in
`MAP.md`.

**Next best steps, in order.** ADR-049 routes hard brush/eraser dabs through
Rust in the browser with TypeScript fallback verified in headless Edge (14 dab
calls, no fallback notice); ADR-050 records the native project writer, ADR-054 adds Image Size, ADR-055 adds the PSD vector-mask write path (full geometry read-back closed by ADR-057) and ADR-056 adds rect-selection Delete and ADR-058 adds the PSD writer, each with a green replay/lift at 0.0 % fallback; ADR-104 adds Solarize recording and ADR-105 adds Offset recording with a bounds-guard parity fix. (1) Record and wire remaining
tool/UI/PSD-writer scenarios and widen the bridge to soft brushes and other
commands. (2) Finish per-character text spans/IME and PSD
vector/pattern/text-warp round-trip. (3) macOS bundles and signing are deferred by user decision (ADR-071); the
unsigned Linux tarball and Windows ZIP at 1.18.14 are verified.
Read `MAP.md` for unit state and `DECISIONS.md` ADR-007/011/016/044-056 before
changing architecture.

## State (2026-11-24)

- `app/rust` is a Cargo workspace: `blend-rs`, `guazzo-core`, `guazzo-format`, `guazzo-wasm`, `guazzo-app`, `scenario-rs`.
- `guazzo-core`: 363 tests. `guazzo-format`: 21 tests (PSD round-trip, live text with per-run font/size/colour/decorations, layer effects, 15 adjustment kinds, colour lookup, solid fills, live linear/radial gradients, pixel/adjustment masks, smart-object sources, flatten fallback, header). `blend-rs`: 3 tests. `scenario-rs`: 1 test,
- Native app: brush/eraser/fill with hardness/opacity/flow, selections (rect/ellipse/lasso/wand),
  adjustments (all 17 kinds with dialogs), all 30 filters in a grouped gallery with parameter dialogs, layers/blend/opacity/reorder, history panel, zoom/pan, autosave v2 + restore (platform data dirs, `GUAZZO_AUTOSAVE_DIR` override),
  PNG/PSD import/export, text tool create/edit (cosmic-text, installed-font picker + TTF/OTF/WOFF/WOFF2 loading, underline/strike, wrapped boxes, per-run rich editor), menu bar + canvas context menu,
  cut/copy/paste, image/canvas resize, rotate/flip/crop/trim, PNG/JPEG/WebP export.
  `guazzo-app`: 76 tests (5 text raster, rich per-run raster, per-run editor round-trip, run-editor targets edited layer, 4 tab lifecycle, drag-drop, drag-to-reparent layer, layer property undo, layer duplicate, group nesting/undo, group/ungroup, move into/out of group, raise/delete undo, row context menu covered indirectly, clone/dodge, mask hide/reveal, crop/undo, gradient endpoints, shape fill, perspective identity, adjustment layer edit/undo, live adjustment-layer preview/cancel, platform autosave paths, all adjustment kinds build specs, black-white band order, effects dialog/undo, pen path selection, move shift, pattern stamp, colour replace, background eraser, magic eraser, quick selection add/subtract, polygonal/magnetic lasso, pencil, mixer, sampler, count/ruler, notes, patch copy, merge down, flatten, text wrap, text style round-trip, imported multi-run text preservation, real multiline recipe breaks, new-document preset/dimensions/background, selection undo/redo, Select ▸ Modify + Grow/Similar/Colour Range/Refine, whole-canvas copy, centre-cropped paste, merged copy, overview thumbnail downscale, one overview card per tab, session annotations across tab switches, filter spec table, selection-aware solarize, smart-object convert/rasterize undo, rasterize-type undo, WOFF1 decode, WOFF2 fixture decode, malformed WOFF rejection), builds and runs. Screenshots: `docs/native-app.png`, `docs/tab-overview.png`, `docs/filter-gallery.png`.
- `cargo test --workspace` = 723 tests (ag-psd 258, core 363, app 77, format 21, blend 3, scenario 1, wasm 1), `cargo clippy --workspace --all-targets -- -D warnings` green.
- Visual smoke of the per-run `Text Runs` modal is blocked in this tool environment: a minimal eframe window also paints a blank white client area here, while `update` completes. Re-verify on a normal desktop session; modal state/apply are covered by app tests.
- Packaging (ADR-071): `dist/Guazzo-1.18.14-windows-x64.zip` is staged from the user-supplied verified release (8 files). `rust/package-linux.sh` ran in Docker (`rust:1.99-slim-bookworm`) and produced `dist/Guazzo-1.18.14-linux-x86_64.tar.gz` with a valid ELF binary, desktop file, LICENSE, NOTICE and README; headless launch stops at the missing display, as expected. macOS and signing are deferred by user decision.
- The native app does: new/open/save project, import/export PNG, import/export PSD (raster, groups, masks, basic live text, layer effects, 15 adjustment kinds, colour lookup, solid fills and live linear/radial gradient fills; unsupported kinds and pattern/masked fills flatten),
  brush/eraser/fill, move, pattern stamp, colour replace, background eraser, magic eraser, quick selection, polygonal lasso, magnetic lasso, pencil, mixer, patch, retouch tools (eyedropper/clone/heal/dodge/burn/sponge/blur/sharpen/smudge/red-eye), live adjustment layers (17 kinds, preview while editing), layers panel (duplicate/merge down/flatten, drag-to-reparent, undoable visibility/lock/blend/opacity), smart object convert/rasterize/replace-contents and rasterize type, undo/redo, fit canvas, status bar, tabs, tab overview (Ctrl+Tab / Overview button), Quick Mask (Q — paint the selection itself), drag-and-drop open.

## Next

1. UI parity: per-character spans/wrap/IME,
   HiDPI polish. Tabs, the tab overview, the 30-filter gallery and WOFF decoding are done.
2. PSD wave 5: text warp/richer run mapping, richer effect descriptors, vector shapes/pattern fills; conformance
   against the ag-psd 166 PSD + 10 PSB corpus.
3. Whole-app recording + facade replay (ADR-007/ADR-011) before the lift; then delete the TS app.

## Commands

```bash
# browser: tests, then opt-in Rust engine
cd app
node scripts/ci.mjs
node scripts/serve.mjs          # open the printed URL with ?engine=wasm

# after editing src/engine/wasm.ts, rebuild the adapter + bundles
node scripts/build-desktop.mjs

# browser WASM smoke + native workspace
cd rust/guazzo-wasm && node build.mjs && node test-engine.cjs
cd ..
cargo test --workspace
cargo run -p guazzo-app
rust-anything map .
```

## Pitfalls

- After editing `src/engine/wasm.ts`, run `node scripts/build-desktop.mjs`, not just
  `tsc`: `tsconfig.json` excludes the adapter, so a stale `dist/engine/wasm.js` exists
  and every Rust call falls back instead of failing loudly. The Trim round hit exactly
  this (status `Rust engine unavailable`).
- Normalize touched files to LF. Python edits previously introduced CRLF and broke
  line-sensitive pins.
- Do not revert unrelated user changes under `app/`; inspect `git status` first.
  The browser WASM path is opt-in (`?engine=wasm`), so the original app must stay
  runnable at all times.
- `tile.data` is straight RGBA8; masks store inverse coverage in the red channel.
- `blend` stays the only recorded unit until the whole-app recording exists.

## Objective audit (current)

Achieved: native egui editor with 723 Rust tests (ag-psd 258, core 363, app 77, format 21,
blend 3, scenario 1), 79/79 recorded WASM conformance cases, 826 browser tests, project/
autosave/TIFF/raster/PSD formats including live text, effects, adjustments,
fills, gradients, masks and smart-object sources, and a verified 1.18.3 Windows
portable ZIP, a verified unsigned Linux tarball at 1.18.14, and version lockstep at 1.18.14. Browser WASM bridge covers Export As, Flatten, Merge Down,
Duplicate/Add/Delete Layer, visibility/lock, layer blend, group authoring,
raise/lower, Image rotate/flip, Image/Canvas Size and Trim, Layer Mask fill from selection, selection Smooth (expand/contract), Layer rename, Select and Mask refinement, Free Transform, Perspective Crop browser route, Layer effects UI, each with TypeScript
fallback.

Not achieved: replacing the TypeScript UI engine behind the current canvas (most
edit commands still run in TypeScript), recording the browser UI/tool system and
remaining format writers, macOS bundles and signing (deferred by user decision). Visual smoke of new UI is also blocked
in this tool environment (minimal eframe windows paint blank here). Do not mark the
rewrite goal complete until those are addressed.

## ADR-153 - Current-source unsigned bundles rebuilt

The accepted ADR-071 artifacts remain untouched. Fresh unsigned 1.18.14 bundles were built from the current Rust sources into isolated paths: dist/current-source-1.18.14-windows-x64.zip (5,352,850 bytes, SHA256 BBB7989EEA1FE73B8C51B7EEB4C0E5A30CFDA1068A3736300759B943D4067686) and dist/current-source/Guazzo-1.18.14-linux-x86_64.tar.gz (8,339,374 bytes, SHA256 6C58BBEFB064B248235792AD6DB2ADE60FEDC1E98145BBC364414206B362226E). The Windows ZIP was staged from cargo build -p guazzo-app --release and contains Guazzo.exe, LICENSE, NOTICE, README.md and THIRD-PARTY-NOTICES.md. The Linux tarball was built in Docker with rust:1.99-slim-bookworm; the extracted binary starts and exits cleanly, failing only because no WAYLAND/DISPLAY is set. macOS and signing remain deferred under ADR-071.

## ADR-154 - Layer effects UI routes through WASM

A Layer Style modal is now reachable from the Layers card FX button and the layer context menu. It edits all eight editable style families (drop shadow, inner shadow, outer glow, inner glow, bevel, colour overlay, gradient overlay and stroke) through normalizeLayerEffects. When the WASM engine is enabled, setLayerEffectsWithWasm in src/engine/wasm.ts calls Engine.set_layer_effects through wasmSetLayerEffectsCall and rustLayerFlag; otherwise the original TypeScript engine applies layer.effects and records a propertyCommand. The existing effects_set op, gated port, both CLI backends and layer-effects recording scenario already cover this operation, so recording counts stay 90 app / 91 unit, 90/90 replay, 0.0 % fallback (0/90), gate 91/91. CI 81 files / 826 tests, fmt/test/clippy/test-engine 0, conformance 79/79; app replay 90/90 original and facade. Protected src/main.ts was edited under the user authorization for UI routes; macOS and signing remain deferred under ADR-071.

## ADR-155 - Fresh unsigned release built in a clean folder

A fresh 1.18.14 unsigned release was staged in `rust/dist/fresh-1.18.14/` from the current source after ADR-154 and all five review passes. Windows: `Guazzo-v1.18.14.zip` (6,162,659 bytes, sha256 0b690d57dd404306828b08e8af1f02aa3f1819c08031221c28b9649a0fed7e93) rebuilt with `cargo build -p guazzo-app --release`. Linux: `Guazzo-1.18.14-linux-x86_64.tar.gz` (8,341,283 bytes, sha256 0644b70b985e0e8929d9604f477d9966cf4ae3e9c05ed4720b87c74b8f3c63b8) built in Docker `rust:1.99-slim-bookworm`; the extracted binary starts and fails only on missing display. The canonical release scripts stayed untouched because the tree is dirty and signing is deferred under ADR-071; accepted ADR-071 and ADR-153 artifacts were not overwritten.

## ADR-156 - Native egui layout mirrors the browser workspace

The native front end now uses the browser-style workspace: a scrollable 52px left tool rail with all 38 tools and Quick Mask, a single-row top tool-options bar, the centre canvas, and a scrollable 286px right stack of collapsible panels (Layers, History, Histogram, Info, Adjustments, Tonal, Filters, Colour). The dark palette is unchanged. `cargo check -p guazzo-app`, `cargo fmt --all` and `cargo clippy -p guazzo-app --all-targets -- -D warnings` are green. The release was rebuilt from this source: `rust/dist/fresh-1.18.14/Guazzo-v1.18.14.zip` (6,171,450 bytes, sha256 0982c359cad3798d3235f48a24b7653e30a5060d06632cdc8e2069f95d79ad12, verifyArchive ok) and `rust/dist/fresh-1.18.14/Guazzo-1.18.14-linux-x86_64.tar.gz` (8,336,552 bytes, sha256 e55c0ba26976831f5df8310b28c436c75446d7b3c21b54f86371bbfc917d20fb; binary fails only on missing display). No engine, recording or gate counts change: 90 app / 91 unit cases, 90/90 replay, 0.0% (0/90), gate 91/91. macOS bundle and signing remain deferred under ADR-071.

## ADR-157 - Native tool rail and menu refinements

The native egui front end now shows an icon for every tool on the left rail, with a compact/uncompact toggle that switches between one and two columns, and the foreground/background colour pickers at the bottom of the rail. File operations were removed from the top toolbar because they are already in the File menu. Top menu dropdowns now switch on hover via a stable-id `top_menu_button` helper and `MenuState::from_ui`, and the Filter dropdown is scrollable. The tool settings bar is one line with a rightmost `›` overflow menu. `cargo check`, `cargo fmt --all` and `cargo clippy -p guazzo-app --all-targets -- -D warnings` are green. The release was rebuilt from this source: `rust/dist/fresh-1.18.14/Guazzo-v1.18.14.zip` (6,190,453 bytes, sha256 bf1368894458e16c99cebfff3faaf2a013a40e81cb7fc05cb6bcee7efbe876da, verifyArchive ok) and `rust/dist/fresh-1.18.14/Guazzo-1.18.14-linux-x86_64.tar.gz` (8,351,911 bytes, sha256 76ec68cca99030a765188977717ce36b01019b7ec87108b01ccfe0c9e0b3d5b8; binary starts and fails only on missing display). Counts unchanged: 90 app / 91 unit cases, 90/90 replay, 0.0% (0/90), gate 91/91. macOS and signing remain deferred under ADR-071.

## ADR-158 - Readable native tool icons and Layers panel

Replaced the missing-glyph Unicode tool icons with procedurally drawn egui line icons (`draw_tool_icon`), so all 38 tools render visibly instead of empty squares. The rail compact toggle moved into the always-visible top toolbar (`<`/`>`), so it stays reachable on narrow windows. The Layers panel now mirrors app-single.html: panel-level Blend and Opacity controls, per-layer eye/thumbnail/lock/mask buttons, an FX badge, and a footer of action buttons (new, duplicate, raise, lower, merge, style, delete). Rust-only UI change; no engine, recording or WASM changes. Fresh release restaged from current source: Windows `Guazzo-v1.18.14.zip` SHA256 84c64cd66f3fc414b342a413009d74540d0044244f67a2e5b56409c5b222a51c; Linux `Guazzo-1.18.14-linux-x86_64.tar.gz` SHA256 a3df35deea4a8d05e17cb42fa99a8f6fe3ebfad7fa0dcb187f8fdda3068f19f0. `cargo check`, `cargo fmt --all` and `cargo clippy -p guazzo-app --all-targets -- -D warnings` all pass. Counts unchanged: 90 app / 91 unit cases, 90/90 replay, 0.0% (0/90), gate 91/91.

## ADR-159 - Native tool rail uses the browser icon set

The native egui rail now renders the same 24x24 stroke icons as app-single.html, generated into guazzo-app/src/icons_data.rs from src/ui/icons.ts. Tool buttons shrank to 26x26. The compact toggle was removed from the left rail and placed at the rightmost edge of the toolbar via a right-to-left layout so it stays reachable on narrow windows.

## ADR-160 - Canvas text editing follows Photoshop conventions

The Text tool now creates an on-canvas bounding box instead of a separate text popup: a dashed four-segment rectangle with four corner handles and a rotate handle, an inline multiline TextEdit, and Apply/Cancel buttons on the box. Dragging inside moves the box, corners resize it, the top handle rotates it. Commit rasterises and stamps the layer with angle-aware raster rotation and stores the angle in the text recipe; the original dialog path remains available for rich runs.

## ADR-161 - Native UI corrections from user review

The compact tool-rail toggle is back at the top of the left rail, and the toolbar overflow menu is labelled with three dots so it is visible as the tool-options affordance. Canvas text now commits with Enter and cancels with Escape, with no Apply/Cancel buttons, and shows a live rasterised preview rendered at the box position and rotation. Duplicate tool pictograms were replaced with distinct hand-authored icons for Magic Eraser, Burn, Sharpen and Smudge. Recording counts are unchanged: 90 app / 91 unit cases, 90/90 replay, 0.0% (0/90), gate 91/91.

## ADR-162 - Canvas text edits stay true to their box

Canvas text now keeps its box and its pixels in agreement: rotated layers reopen with their saved angle, hit-testing follows the rotated rectangle, and committed stamps are offset to account for the expanded rotated raster. The box height auto-fits the raster, the preview is centred on the box, and resize/rotate drags use coordinates local to the rotated box so opposite corners stay anchored. Enter commits and Escape cancels as before.

## ADR-163 - Text tool rewritten around shared rasterisation

The native Text tool now handles keyboard input directly on the canvas: Event::Text and Paste insert text; Backspace, Delete, arrows, Home and End edit; Enter applies and Escape cancels. The invisible TextEdit overlay was removed as the source of the caret/preview mismatch. One rasterisation path now drives the live preview, the blinking caret position and the committed pixels. Research basis: storytold/artcraft (shared measurement, dashed box, transform handles) and Adobe Photoshop (direct typing, dashed reflow box, separate transform). No engine or recording change; counts stay 90 app / 91 unit, 90/90 replay, 0.0 % (0/90), gate 91/91.

## ADR-164 - Canvas text typing focus restored

Typing did nothing after the rewrite because keyboard events were only processed while the canvas painter response had focus, and focus was never requested. Focus is now requested on the canvas response whenever a text box is active and events are processed unconditionally. Gates green: cargo check/fmt/clippy 0, CI 81 files / 826 tests. Fresh unsigned bundles: Windows 84c64cd66f3fc414b342a413009d74540d0044244f67a2e5b56409c5b222a51c, Linux a3df35deea4a8d05e17cb42fa99a8f6fe3ebfad7fa0dcb187f8fdda3068f19f0.

## ADR-165 - Canvas text edits survive every frame
Keyboard edits were being dropped when the overlay hit its handled branch. The overlay now stores the mutated box whenever a canvas text box still exists; Escape and Enter clear it first. Rust gates and CI green; fresh unsigned bundles rebuilt (Windows 84c64cd66f3fc414b342a413009d74540d0044244f67a2e5b56409c5b222a51c, Linux a3df35deea4a8d05e17cb42fa99a8f6fe3ebfad7fa0dcb187f8fdda3068f19f0). Counts unchanged 90 app / 91 unit, 90/90 replay, 0.0% (0/90), gate 91/91.

## ADR-166 - Caret alignment and per-tool options in the native UI

The canvas text caret now measures the prefix and current line with the same wrap width as the preview and positions itself relative to the preview raster, so its size and alignment follow the rendered text (Left/Center/Right). The native top bar is now contextual: brush-like tools keep Size/Hardness/Opacity/Flow, Gradient shows Linear/Radial, From/To colours with alpha and Angle, and other tools show their own name; Undo/Redo/All/None/Invert stay persistent. Gradient alpha and angle states are wired into apply_gradient. Gates: cargo check/fmt/clippy 0, CI 81 files / 826 tests. Counts unchanged 90 app / 91 unit, 90/90 replay, 0.0 % (0/90), gate 91/91. Windows zip SHA256 84c64cd66f3fc414b342a413009d74540d0044244f67a2e5b56409c5b222a51c; Linux tarball SHA256 a3df35deea4a8d05e17cb42fa99a8f6fe3ebfad7fa0dcb187f8fdda3068f19f0.

## ADR-167 - Contextual options for every native tool

Every Tool variant now has its own contextual control strip in the native top bar. Brush-like tools keep Size/Hardness/Opacity/Flow and add Scatter/Count, pattern controls, tolerance/reset or read-only mode chips as appropriate; Shape exposes Fill/Stroke/Width and Sides/Radius; Fill exposes Tolerance/Opacity; Text exposes font, style, alignment, size and colour; Eyedropper/Sampler expose sample size and Clear; Patch/Note/Crop/Perspective/Count/Ruler/Move/selection tools expose their own hints or actions. Undo/Redo/All/None/Invert stay persistent. New backing state (eyedropper_size, shape_sides, shape_radius, shape_stroke_width) is wired into sampling, bucket fill and shape rendering. Controls without native state (Contiguous, Clone Aligned, marquee shape, pen freeform, brush tip/smooth/airbrush/pressure/second tip, mode dropdowns) are shown as read-only hints. Fresh unsigned 1.18.14 bundles: Windows zip SHA256 84c64cd66f3fc414b342a413009d74540d0044244f67a2e5b56409c5b222a51c, Linux tarball SHA256 a3df35deea4a8d05e17cb42fa99a8f6fe3ebfad7fa0dcb187f8fdda3068f19f0. Counts unchanged 90 app / 91 unit, 90/90 replay, 0.0 % (0/90), gate 91/91. Goal dismissed; macOS/signing deferred under ADR-071.

## ADR-168 - Full behavioural parity for tool options

All remaining read-only tool-option chips were replaced with real native controls and wired into engine behaviour. Contiguous now threads into flood/region fills (Bg Erase and Colour Replace widen to whole-document matching because their per-dab core has no flood flag); Clone Aligned preserves the sample offset across dabs; Marquee Shape offers Rectangle/Single Row/Single Column; Pen Freeform collects a polyline selection; Brush Tip, Smooth, Airbrush, Pressure, second tip and second size feed dab generation (pressure uses Touch.force where reported and is documented as mouse-neutral); Dodge/Burn/Sponge/Focus modes are ComboBoxes routed into their option structs. No core crate changes were needed. Gates green: cargo check/fmt/clippy, CI 81 files / 826 tests, lockstep 1.18.14. Fresh unsigned Windows zip SHA256 84c64cd66f3fc414b342a413009d74540d0044244f67a2e5b56409c5b222a51c and Linux tarball SHA256 a3df35deea4a8d05e17cb42fa99a8f6fe3ebfad7fa0dcb187f8fdda3068f19f0; Linux binary starts in Docker and fails only on missing display. Counts unchanged: 90 app / 91 unit, 90/90 replay, 0.0 % (0/90), gate 91/91. Goal dismissed; macOS/signing deferred under ADR-071.

## ADR-169 - Layer readability, wrapped toolbar, filters and text performance

The Layers dock now sits in a dark frame with clearer row spacing, the top tool strip wraps instead of clipping, History has a right-side gutter, and the Filters dock offers a dropdown of all 30 engine filters plus an inline Amount. Text editing no longer rebuilds a font system and glyph cache on every frame: text_tool.rs keeps a shared TextEngine, main.rs caches the preview raster/texture by content, size, colour, alignment, font and wrap width, and the caret uses a single measure_text layout pass. The gradient unit test was repaired by setting both endpoint alphas to 100 so it checks colour interpolation independently of the default opacity. Full gates green: CI 81 files / 826 tests, cargo workspace tests 0, fmt 0, clippy 0, wasm engine smoke 0, conformance 79/79, and cargo test -p guazzo-app --bin guazzo 77 passed. Counts unchanged: 90 app / 91 unit cases, 90/90 replay, 0.0 % (0/90) fallback, scenario-rs gate 91/91. Final worktree re-verification: build 0, 90/90 replay at 0.0 % (0/90), lift 0 on the pure-Rust binary with all checks green and the original untouched. Goal dismissed; macOS and signing remain deferred under ADR-071.

## ADR-170 - Release folder refreshed from current source

D:/Downloads/Guazzo-v1.18.14 was replaced with the current 1.18.14 build. Windows: node scripts/build-desktop.mjs then cargo build --release in src-tauri produced Guazzo-v1.18.14.exe (SHA256 183f029e4a0522c94360a1b75c5b445b8fa95966e49b4bc7466a07d1bb158de5) and app-single.html (fe9b53cdd468033ec1fb5baf1fe5ec0af3a1a848bd99e105ac396071ed183b34); deterministic Guazzo-v1.18.14.zip is 3,128,525 bytes with SHA256 b260d402ac534e6ae82e15fa17c0ddb4a44746ccc7d8a0c903180bf433651856 and passes verifyArchive. Linux: cargo build -p guazzo-app --release in Docker rust:1.99-slim-bookworm produced Guazzo-1.18.14-linux-x86_64.tar.gz (8,401,621 bytes, SHA256 555f3ecbc9f377fb5f040f9bf340ee1d863743a435dc180fc28b2ef2a9b5b04d); the extracted native GUI binary is ELF and starts but exits on the expected missing WAYLAND/DISPLAY error. The destination folder now has 12 files (eight portable Windows files, the ZIP, ZIP checksum, Linux tarball and ARTIFACT-SHA256SUMS.txt); every checksum verifies, no Low integrity label remains on the exe or DLL, and CI is green at 81 files / 826 tests with version lockstep 1.18.14. Canonical release scripts stayed untouched because the tree is dirty; macOS and signing remain deferred under ADR-071.

## ADR-171 - Click-outside commit and click-again text editing

Canvas text now commits when the user clicks outside the editable box, either on another part of the canvas or on another UI widget. Clicking an existing text layer reopens the box at the stored recipe position, restores its font, colour, size and alignment, and places the caret at the end. The committed raster is stamped at the same centre as the on-canvas preview instead of the box origin, so reopened boxes line up with the visible glyphs. Full gates green: CI 81 files / 826 tests, cargo workspace tests 0, fmt 0, clippy 0, wasm engine smoke 0, conformance 79/79, and cargo test -p guazzo-app --bin guazzo 77 passed. Counts unchanged: 90 app / 91 unit cases, 90/90 replay, 0.0 % (0/90) fallback, scenario-rs gate 91/91. Goal remains dismissed; macOS and signing stay deferred under ADR-071.

## ADR-172 - Release folder refreshed with the native Windows build

Rebuilt D:/Downloads/Guazzo-v1.18.14 from current source after the text commit/reopen fix. Windows WebView2 exe SHA256 54a45fefd3af37b3a8dc28a8cba47aebf08ee169b9eb00d93c8d299705748a56, native Windows egui exe SHA256 5d13b01beecc20f6a69719dc15134dc2fd1a09faf5aa33ed1de908122273e6eb, app-single.html fe9b53cdd468033ec1fb5baf1fe5ec0af3a1a848bd99e105ac396071ed183b34, deterministic ZIP eefaa8260f17d23da38ac9fa9aec69f7b7f21f9010dccefe122c98477a958639, Linux tar 0d8d21e8138cc11f826879977d7cf334ef3446e2b97efabb498dde616573c623. README now points users to the native egui exe for the latest text-tool behaviour, and ARTIFACT-SHA256SUMS.txt covers it. Linux tar was rebuilt inside Docker so the binary keeps its executable bit; it starts and fails only on a missing display. Both SHA256SUMS.txt and ARTIFACT-SHA256SUMS.txt verify; the ZIP passes verifyArchive; CI is green at 81 files / 826 tests with lockstep 1.18.14. Counts unchanged: 90 app / 91 unit cases, 90/90 replay, 0.0 % (0/90) fallback, gate 91/91. Goal remains dismissed; macOS and signing remain deferred under ADR-071.

## ADR-173 - Distinct Layers card and single-line tool options

The Layers dock now wraps the whole panel in a dark card (rgb(14,16,20), 10x8 margin, grey border) and the layer rows sit in a second darker inset (rgb(11,13,17)) with 10px spacing. The tool options bar is now a single horizontally scrollable line with a persistent rightmost > button; clicking it expands the full wrapping control set and shows < to collapse. Tool option rendering moved into GuazzoApp::toolbar_controls and a toolbar_overflow state was added. Full gates green: CI 81 files / 826 tests, fmt 0, workspace tests 0, clippy 0, wasm engine smoke 0, conformance 79/79. Counts unchanged: 90 app / 91 unit cases, 90/90 replay, 0.0 % (0/90) fallback, scenario-rs gate 91/91. Goal remains dismissed; macOS and signing stay deferred under ADR-071.

Release folder D:/Downloads/Guazzo-v1.18.14 refreshed with these fixes: native Windows exe SHA256 c7b9152bef5b0d79e642af9b74c5f932d4691ccc32da1710bc04e594205948bc and Linux tar SHA256 c8e334e7d7b3370854715abadc0403a87d0287e0ad01ab5b6bc1fcd82f35008c. The WebView2 ZIP/manifest are unchanged (ZIP SHA256 eefaa8260f17d23da38ac9fa9aec69f7b7f21f9010dccefe122c98477a958639). Both ARTIFACT-SHA256SUMS.txt and SHA256SUMS.txt verify, the ZIP passes verifyArchive, and the Linux tar extracts and fails only on missing WAYLAND/DISPLAY.

## ADR-174 - Floating tool options and resizable dark Layers list

The toolbar no longer expands into three rows. Its rightmost toggle now opens a floating, resizable `Tool options` window anchored to the top-right; the main bar stays a single horizontally scrollable row and shows only a short label while the floating panel is open. The Layers dock is wrapped in `egui::Resize` (id `layers_dock_resize`, default 260 px high, minimum 200x120) so it can be dragged larger or smaller, and the fixed 240 px list cap was removed. The small layer-list box is now much darker (`rgb(6,7,10)`) while the surrounding panel is slightly lighter (`rgb(17,19,24)`), making the list clearly visible. Full gates green: CI 81 files / 826 tests, fmt 0, workspace tests 0, clippy 0, wasm smoke 0, conformance 79/79. Native Windows exe SHA256 6a4bdc83f48c0e711a10c71a479e1a444cd426297d75c4897f90c5464335e912; Linux tar SHA256 bdcb04edf1eb613f7eeda8c776c41b0b940108722b6aa4b363872fcbb1ba463f; WebView2 ZIP unchanged eefaa8260f17d23da38ac9fa9aec69f7b7f21f9010dccefe122c98477a958639. Counts unchanged: 90 app / 91 unit cases, 90/90 replay, 0.0 % (0/90), gate 91/91. Goal remains dismissed; macOS and signing deferred under ADR-071.

## ADR-175 - Toolbar scroll removed and floating options window movable

The user rejected both the horizontal scroll feel and a non-movable options window. The main tool strip no longer uses ScrollArea::horizontal; its controls render directly in a clipped single line and the rightmost toggle opens a floating Tool options window. That window is explicitly movable and resizable, so it can be dragged anywhere while the main bar stays one row. Full gates green: CI 81 files / 826 tests, fmt, workspace tests, clippy, wasm smoke, conformance 79/79. Counts unchanged: 90 app / 91 unit cases, 90/90 replay, 0.0 % (0/90) fallback, gate 91/91. Release refreshed at D:/Downloads/Guazzo-v1.18.14: native Windows exe SHA256 475ca1c150eb5b53f04fe662d001950b07d4dbec95f3033c824bf7f9a0df2c0a, Linux tar SHA256 e5646a2ccad7ca00eba126f548828619d523fd75028321afe425b4e3fcee712e, WebView2 ZIP unchanged SHA256 eefaa8260f17d23da38ac9fa9aec69f7b7f21f9010dccefe122c98477a958639. ARTIFACT-SHA256SUMS.txt verifies, ZIP verifyArchive passes, Linux tar has executable bit and fails only on missing WAYLAND/DISPLAY. macOS and signing remain deferred under ADR-071.

## ADR-176 - Phase 1A full transform core landed

Phase 1A of the Free Transform sprint added `rust/guazzo-core/src/full_transform.rs` with `FullTransformSpec`, `WarpSpec`, `SmartPlacement`, projective/skew/bounded-warp grid ops, `transform_layer_full`, `transform_selection` and `transform_smart_placement`. Existing `TransformSpec` callers are untouched. Five focused Rust tests pass and the core library has 368 tests. All main gates green: CI 81 files / 826 tests, cargo fmt 0, workspace tests 0, clippy 0, wasm engine smoke 0, conformance 79/79. Builder call: a new module was used instead of extending `TransformSpec` to protect existing callers; `SmartPlacement` is defined but not wired into `SmartSource` serialization until Phase 1C. No TS/WASM/scenario changes yet, so counts stay 90 app / 91 unit, 90/90 replay, 0.0 % (0/90), gate 91/91. Goal remains dismissed; macOS and signing deferred under ADR-071.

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
