# Photoshop parity core sprint - implementation plan

Prepared 2026-11-30 after user approval of `docs/superpowers/specs/2026-11-30-photoshop-parity-core-sprint-design.md`.

The named `superpowers:writing-plans` skill is not installed in this environment, so this is the equivalent plan written directly from the approved design. No implementation starts until this plan is accepted; acceptance is implied by the user's "approved" reply unless they ask for changes.

## Working rules

- Work in MAIN: `C:\Users\melodi\Documents\deepseek-harness\default-workspace\app`.
- One phase at a time. Do not edit the eight protected TypeScript files.
- Use Node `.cjs`/`.mjs` helpers in the linked worktree for writes to MAIN paths; UTF-8 no-BOM, CRLF→LF.
- Every deterministic engine change gets a scenario case and mirrored TS/WASM transcripts.
- UI-only changes get Rust unit tests in `main.rs` and do not change recording counts.
- Refresh the release folder only after Phase 6.
- No commits or pushes without an explicit request.

## Gate commands (run after every phase)

```powershell
cd 'C:\Users\melodi\Documents\deepseek-harness\default-workspace\app'
node scripts/ci.mjs
cd rust; cargo fmt --all -- --check; cd ..
cargo test --workspace --all-targets --manifest-path rust/Cargo.toml
cargo clippy --workspace --all-targets --manifest-path rust/Cargo.toml -- -D warnings
node rust/guazzo-wasm/test-engine.cjs
node rust/guazzo-wasm/conformance.mjs
```

Final worktree verification after Phase 6: build front door, replay against recorded cases at 0.0% fallback, then `rust-anything app lift .` with all checks green.

## Phase 1 - full Free Transform

### 1A Core math and ops

Files:
- `rust/guazzo-core/src/transform.rs` (extend `TransformSpec`; add projective/skew/distort and bounded mesh-warp ops).
- `rust/guazzo-core/src/lib.rs` or a new `warp.rs` if the warp mesh deserves its own module.
- Rust unit tests next to the ops.

Steps:
- [ ] Extend `TransformSpec` with `skew_x`, `skew_y`, corner distort deltas, perspective weights, warp grid control points, reference point and `keep_aspect`.
- [ ] Implement bounded 5x5 grid warp with bilinear sampling; keep tile-engine limits.
- [ ] Add `transform_selection(document, selection, spec)` that cuts selected pixels, transforms them and composites back with alpha preserved.
- [ ] Add smart-object placement transform state and render path; transforming a smart object edits placement, not source pixels.
- [ ] Unit-test every mode, reference point, keep-aspect, selection gating and smart-object losslessness.

Validation: focused `cargo test -p guazzo-core`; then the full gate block.

### 1B Oracle, WASM, CLI and scenarios

Files:
- `engine-scenario.ts` (new ops; local helper or new non-protected `full_transform.ts`).
- `scripts/engine-cli.mjs` (TS/WASM backends).
- `rust/guazzo-wasm/src/lib.rs` (facade ops if conformance needs them).
- `rust/scenario-rs/src/port.rs` (gated Rust port).
- `rust/app-scenarios/*.json`, `rust/whole-app.inputs.jsonl`, `rust/scenario-rs/inputs.jsonl`.
- `scripts/single-file.mjs` only if a new `src/engine/*.ts` module is added (add to ORDER).

Steps:
- [ ] Mirror each new op in the TS oracle without touching `src/engine/transform.ts`.
- [ ] Add WASM facade methods and CLI backend arms; use `BigInt` for any `i64` parameters.
- [ ] Add one scenario case per transform mode, plus selection and smart-object placement cases.
- [ ] Record and verify byte-identical TS/WASM transcripts; update counts from 87/88 to the new totals.
- [ ] Run scenario-rs record/build/diff/gate and app record/replay/facade replay.

Validation: scenario-rs gate all green; app replay original + facade; full gate block.

### 1C Native UI

Files: `rust/guazzo-app/src/main.rs`, possibly `rust/guazzo-app/src/text_tool.rs`-style helper if needed.

Steps:
- [ ] Add `Transform` canvas mode with bounding box, reference-point locator, corner/edge handles, rotate handle and Warp toggle.
- [ ] Add options bar controls: W/H scale, Angle, Skew X/Y, Distort offsets, Perspective, Warp preset/strength, Keep Aspect, Reference Point.
- [ ] Render a temporary preview grid; commit the same core op as one undo entry; Escape/Cancel leaves document and history unchanged.
- [ ] Route selection-active transforms to `transform_selection`; smart objects to placement; otherwise whole active layer.
- [ ] Add Rust unit tests for handle math, option parsing, commit/cancel and selection gating.

Validation: `cargo check -p guazzo-app --bin guazzo`, focused bin tests, full gate block.

## Phase 2 - mask workflow completion

Files: `rust/guazzo-app/src/main.rs`, core bake op already present.

Steps:
- [ ] Add **Layer > Mask > Add Mask from Selection** calling `add_layer_mask(true)`.
- [ ] Add **Layer > Mask > Apply/Bake Layer Mask** calling core bake with one undo entry.
- [ ] Add a visible mask indicator in the layer row; keep Delete Mask.
- [ ] Unit-test new-from-selection alpha, bake, undo and mask deletion.

Validation: focused bin tests; full gate block. No count change unless a new canonical op is added.

## Phase 3 - Selection Brush

Files: `rust/guazzo-app/src/main.rs`.

Steps:
- [ ] Add `SelectionBrush` to `enum Tool`, rail button, icon and display label.
- [ ] Add size/hardness/feather and add/subtract controls; Alt toggles subtract.
- [ ] Paint into a temporary selection buffer on pointer move; merge once on release as one history entry.
- [ ] Unit-test add, subtract, feather limit and undo.

Validation: focused bin tests; full gate block. UI-only; counts unchanged.

## Phase 4 - non-destructive filter stack

Files: core `Layer` state, `rust/guazzo-app/src/main.rs`, `rust/guazzo-format` PSD export fallback.

Steps:
- [ ] Add `filter_stack: Vec<FilterRecipe>` to core `Layer` state and project serialization.
- [ ] Add Filters dock list: enable checkbox, reorder up/down, remove, Add to stack, Bake Filters.
- [ ] Render enabled recipes in order to a temporary grid; keep stored pixels untouched until Bake.
- [ ] Ensure preview and Bake are byte-identical; compose with existing mask/opacity/blend/effects.
- [ ] PSD export flattens unsupported stacks and reports the limit.
- [ ] Unit-test serialization, enable/reorder/remove, preview/bake identity and PSD fallback.

Validation: core tests, format tests, full gate block. Add one scenario case if serialization becomes canonical.

## Phase 5 - panel and model quick wins

Steps:
- [ ] Histogram: per-channel RGB + luma, clipping stats, bounded sampling, no layout flicker.
- [ ] Info: live pointer position, colour under pointer and selection extent; clear on canvas leave.
- [ ] Fill Layers: **Layer > New Fill Layer** Solid/Gradient/Pattern; store editable recipe; render into composite; save/load; PSD flatten fallback with note.
- [ ] Unit-test histogram bins, Info updates and fill-layer round-trip.

Validation: focused bin tests; full gate block.

## Phase 6 - closeout and release

Steps:
- [ ] Update `docs/PHOTOSHOP-NATIVE-PARITY.md` statuses only where tests prove behaviour; keep partial limits.
- [ ] Append one ADR per shipped phase to `rust/DECISIONS.md`, `rust/HANDOFF.md`, `rust/MAP.md` with final counts.
- [ ] Sync MAIN to linked worktree; build front door; replay at 0.0% fallback; `app lift` all checks green.
- [ ] Rebuild native Windows and Linux release binaries; stage in Docker to preserve Linux executable bit; swap into `D:\Downloads\Guazzo-v1.18.14`.
- [ ] Verify `SHA256SUMS.txt`, `ARTIFACT-SHA256SUMS.txt`, ZIP `verifyArchive`, Linux executable bit and display-only startup failure.
- [ ] Remove all helpers/logs; confirm LF/no-BOM and git status; no commits/pushes.
- [ ] Report final hashes and remaining deferred items.

## Decision log carried from the design

- Full Free Transform early: scale, rotate, skew, distort, perspective, bounded grid Warp, selected-content transforms, smart-object placement transforms. Puppet Warp and Content-Aware Scale stay out.
- Filter stack lives in core `Layer` state with byte-identical preview/bake and a noted PSD flatten fallback.
- Protected `src/engine/transform.ts` is never edited; TS oracle additions go in `engine-scenario.ts` or a new non-protected helper.
- Phase 1 and closeout are fixed; phases 2-5 may reorder if a concrete dependency appears.

## Progress note - Phase 1A complete

`rust/guazzo-core/src/full_transform.rs` is added and exported. It keeps `TransformSpec` intact and adds `FullTransformSpec`, `WarpSpec`, `SmartPlacement`, `transform_grid_full`, `transform_layer_full`, `transform_selection` and `transform_smart_placement`, with five focused tests (368 core tests total). All main gates are green. Phase 1B (TS oracle, WASM/CLI, scenarios) and Phase 1C (native UI and smart placement wiring) remain.

Phase 1B note: WASM/oracle/CLI/scenario-rs routes for full_transform and full_transform_selection are green. A tile-aligned bbox mismatch in the TS selection helper was fixed by passing the selection bbox explicitly. Counts 90 app / 91 unit, 90/90 replay, 0.0 % (0/90), gate 91/91.

Implementation note (Phase 1C): Phase 1C adds `Tool::Transform` to the egui app with a live keyed raster preview, transformed quad, corner/edge/rotate handles, reference dot and warp grid. The options bar exposes width/height scale, Keep Aspect, angle, skew X/Y, four perspective pulls, Warp toggle/grid/Bulge-Pinch-Wave/Reset, reference point and X/Y, Apply and Cancel. Pointer-up ends a handle drag; Enter or Apply commits one undo entry, Escape cancels. Selection-active transforms route through `transform_selection`; smart objects store a `SmartPlacement` matrix on core `Layer` and serialize it only when present. Smart rendering re-renders the untouched source at the current footprint and applies `transform_grid_full` to a temporary grid; repeated projective/rotated transforms are approximated because the footprint is axis-aligned, and that limit is documented. Six focused native tests cover commit/cancel, selection gating, reference point/Keep Aspect, smart placement and handle/warp math. Clippy findings in the new code were fixed at lines 4310/4452/4466/12849. Full gates green: CI 81 files / 826 tests, fmt 0, workspace tests 0, clippy 0, wasm engine smoke 0, conformance 79/79; scenario-rs gate 91/91 and app replay 90/90 original plus facade. Counts unchanged: 90 app / 91 unit cases, 0.0% (0/90) fallback. Protected TS files were not touched. Per the approved plan the release folder is refreshed only after Phase 6; no commits or pushes.

## Implementation note - Phase 2 (2026-11-30)

Phase 2 completed: Layer > Mask submenu, validated Add Mask from Selection, Apply/Bake with one undo entry, MASK row badge, four focused tests. Counts unchanged 90 app / 91 unit; full gates and app harness green. Release refresh deferred to Phase 6 per the approved plan.

Phase 3 implementation note (ADR-180): Selection Brush added in `rust/guazzo-app/src/main.rs` with add/subtract, shared brush controls, one-entry undo and four focused tests. Counts unchanged 90 app / 91 unit, gate 91/91, no count or release change.

Phase 4 implementation note (2026-11-30): core `FilterRecipe` + shared `filter_stack` dispatcher, preview/bake byte identity via a temporary full-grid clone, Filters-dock stack controls, optional `filterStack` serialization, and PSD flatten fallback with a note. ADR-181; counts unchanged 90/91.

Phase 5 implemented: Phase 5 of the parity sprint adds per-channel RGB plus luma histogram bins and true black/white clip counts to the native Histogram dock, all in one bounded sampling pass over the shared composite. The Info dock now tracks pointer position, samples the colour under the pointer and reports selection extent, while keeping its canvas/layer/zoom/tool fields. A bounded New Fill Layer dialog creates editable Solid, Gradient and Pattern recipes through the existing core `add_fill_layer` with one undo entry. Four focused Rust tests cover histogram sampling, pointer tracking/clearing, fill-layer undo and recipe round-trip (bin tests 96 passed). Full gates green: CI 81 files / 826 tests, fmt, workspace tests, clippy, wasm smoke, conformance 79/79, scenario gate 91/91, app replay 90/90 original and facade. Counts unchanged: 90 app / 91 unit cases, 0.0% (0/90). No protected files were edited; no release refresh until Phase 6.

Phase 6 implemented: Phase 6 closed the high-value core sprint. MAIN to linked worktree sync passed: front-door build 0, 90/90 cases at 0.0% (0/90) fallback, and `app lift` all checks green on the lifted pure-Rust binary. The unsigned 1.18.14 release folder was refreshed at `D:\Downloads\Guazzo-v1.18.14`: native Windows exe sha256 4a3042bd89b37226e1007487ea3f1d9c1d0a6909151c43d5493cd2c1b0a01668, Linux tar sha256 23c80e5cd8db1cd0130a916711b5c6c0b93ac3eeb19ec865f83fc8fc84eef440, WebView2 ZIP unchanged eefaa8260f17d23da38ac9fa9aec69f7b7f21f9010dccefe122c98477a958639, app-single.html unchanged fe9b53cdd468033ec1fb5baf1fe5ec0af3a1a848bd99e105ac396071ed183b34. Both checksum files verify, ZIP `verifyArchive` passed, Linux tar preserves executable bit and the binary starts but exits only on missing WAYLAND/DISPLAY. Recording counts unchanged: 90 app / 91 unit cases, 90/90 replay, 0.0% (0/90), gate 91/91. No commits or pushes; macOS bundle and signing remain deferred under ADR-071.
