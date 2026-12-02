# High-value Photoshop parity core sprint - design

Prepared 2026-11-30. Status: **design draft, awaiting builder check and approval**.

## Intent and why

`docs/PHOTOSHOP-NATIVE-PARITY.md` compares the native egui Guazzo app against current Photoshop desktop v28.0. The app is already strong on core raster editing (38 tools, 30 filters, 17 adjustments, 27 blend modes, masks, groups, smart objects, live text runs, deterministic recording). The remaining gaps are uneven: a handful are high-value editing capabilities that users will notice immediately, while many others are ecosystem-scale work (Actions, scripting, CMYK/Lab, Filter Gallery, ML selection) or cloud features that an offline editor should not imitate.

This sprint closes the highest-value, locally implementable gaps first. It deliberately does **not** try to become Photoshop. It makes the native app feel complete for everyday raster work and leaves a credible, ordered backlog for the rest.

## Goals

1. Add **full Free Transform** to the native app: scale, rotate, skew, distort, perspective and a bounded grid Warp mode, with reference point, proportional scaling, live preview, commit/cancel, undo, selection-content transforms and smart-object placement transforms.
2. Complete the basic layer-mask workflow in the native UI: **new mask from selection, apply/bake mask, delete mask**.
3. Add a **Selection Brush** tool that paints a selection (add/subtract, size, hardness/feather) rather than painting pixels.
4. Add a bounded **non-destructive filter stack** on layers/smart objects: filters remain editable, toggleable, reorderable and removable without baking pixels.
5. Close three visible panel/model gaps: **per-channel Histogram with clipping stats**, **live Info readouts** (pointer position, colour under pointer, selection extent), and **Fill Layer creation** (solid/gradient/pattern).
6. Keep every existing gate green and refresh the release folder once at the end of the sprint.

## Non-goals

- ML/automatic selection (Select Subject/People/Sky, Refine Hair), Object Selection, content-aware fill/patch/move/remove.
- Persisted vector paths, anchor editing, Curvature Pen, Paths panel, type on path.
- Cloud/generative features (Generative Fill, Firefly model pickers, Neural Filters cloud processing, Libraries, cloud documents).
- CMYK/Lab/Indexed colour modes, 16/32-bit editing, ICC proofing, PSB-size documents.
- Filter Gallery families, Blur Gallery, Camera Raw, Liquify, Vanishing Point, Adaptive Wide Angle, Puppet Warp and Content-Aware Scale. The bounded grid Warp mode is part of Free Transform and is in scope; Puppet Warp is a separate tool and stays out.
- Actions, scripting, plug-ins, droplets, batch processing, saved workspaces, dock rearrangement.
- Full keyboard-shortcut parity and customizable toolbar presets.

## Anti-goals (what would make this a failure even if it technically ships)

- Fake controls: no toggle or slider that does not change real state or pixels.
- Claiming Photoshop parity for features that are only approximations; partial rows must stay partial in the doc.
- Regressing the TypeScript fallback, recording counts, byte-identical CLI transcripts, or the pure-Rust lift.
- Editing any of the eight PROTECTED TypeScript files listed in the project handoff.
- Shipping a release folder whose checksums or native/Linux artefacts do not match current source.

## Constraints

- Native UI code is `rust/guazzo-app/src/main.rs` and helpers; engine work belongs in `rust/guazzo-core` where reusable.
- Engine is an 8-bit sRGB tile engine (`TILE = 256`, max dimension 16384). No colour-managed high-bit pipeline.
- Recording harness currently has 87 app cases / 88 unit cases, 87/87 replay, 0.0% facade fallback, scenario-rs gate 88/88. Full Free Transform adds canonical engine ops, so these counts will increase; the exact new totals are recorded when those cases land. Protected `src/engine/transform.ts` must not be edited; TS oracle coverage for new ops goes in `engine-scenario.ts` and a new non-protected helper module if needed.
- Release refresh is required after native/Linux changes; Windows WebView2 ZIP only changes when the TS bundle changes.
- No network, no credentials, no external services.

## Approaches considered

**A. High-value core sprint (chosen).** Implement the six goals above in small phases, each with focused tests and a gate. Trades breadth for confidence: the app gets the most visible missing capabilities without a rewrite of the layer engine.

**B. Literal full-parity backlog.** Work through every `N` and `P` row in the parity doc, including panels, Filter Gallery, colour modes and automation. Highest theoretical coverage, but weeks of work, high regression risk, and several rows are out of scope for an offline 8-bit editor.

**C. Workflow-first slice.** Choose three workflows (retouch, composite, typography) and close only the gaps that block them. Best perceived coherence, but leaves the parity checklist uneven and makes progress hard to verify.

Approach A was chosen because the native app already has a solid core; the remaining high-value items are locally implementable and can be verified with the existing gates. B and C remain valid later stages, not discarded ideas.

## Chosen design

### Phase 0 - foundation

- Re-read the parity doc and the relevant `main.rs` sections before touching code.
- Add a short design/checklist entry to `rust/HANDOFF.md` once this design is approved.
- Establish a per-phase branchless workflow in the main checkout: one phase at a time, full gates after each, release refresh only at the end.

### Phase 1 - full Free Transform

Current state: `guazzo_core::transform::TransformSpec` has only angle/scale/translation and `transform_layer` transforms a whole pixel layer; the native UI does not call it. The parity doc calls Free Transform the single largest editing gap.

Design:
- Build a `Transform` canvas mode with bounding box, reference-point locator, corner/edge handles, rotate handle, and a Warp-mode toggle with a bounded 5x5 control grid.
- Options bar: Width/Height scale, Angle, Skew X/Y, Distort corner offsets, Perspective strength, Warp grid preset/strength, Keep Aspect and Reference Point.
- Extend `guazzo-core` with projective/skew/distort and bounded mesh-warp ops, plus a `transform_selection` op that cuts the selected pixels, transforms them, and composites them back as one undoable edit. Do not edit protected `src/engine/transform.ts`; mirror new ops in `engine-scenario.ts` using a new non-protected helper module where necessary.
- When no selection is active, transform the active pixel layer contents. When a selection is active, transform only the selected contents. When the active layer is a smart object, edit a stored placement transform instead of resampling the embedded source.
- Live preview renders to a temporary grid; commit applies the same core op as one history entry; Escape/Cancel leaves document and history unchanged.
- Smart-object placement transform becomes part of core layer state and is rendered through the existing smart-source pipeline; PSD export flattens or approximates it with an explicit note.

Acceptance:
- Each mode (scale, rotate, skew, distort, perspective, warp) changes the preview and commits pixel-identical output to a direct core call with the same parameters.
- Reference point and Keep Aspect affect the result exactly as specified; selected-content transform leaves unselected pixels untouched.
- Smart-object transform preserves source resolution; repeated transforms remain lossless relative to the source.
- New canonical ops have scenario cases in `rust/app-scenarios/` and TS/WASM transcripts are byte-identical; counts are updated accordingly.
- Rust unit tests cover each mode, selection gating, smart-object placement and cancel/commit undo.

### Phase 2 - mask workflow completion

Current state: native app can attach, paint and delete pixel masks; Quick Mask paints a selection with rubylith. Core and WASM already have `bake_layer_mask` / `mask_fill_from_selection`, but the native UI never calls bake and every `add_layer_mask` call passes `false` for new-from-selection.

Design:
- Add **Layer > Mask > Add Mask from Selection** using the existing selection and `add_layer_mask(true)`.
- Add **Layer > Mask > Apply/Bake Layer Mask** calling the core bake op and pushing one undo entry.
- Keep **Delete Layer Mask** and the mask button in the layer row; add a visible mask indicator when a mask exists.
- Do not add vector, clipping or group masks in this phase.

Acceptance:
- New-from-selection creates a mask whose alpha matches the current selection and hides the rest.
- Apply/bake composites the masked layer into its unmasked pixels and removes the mask; undo restores both.
- Existing mask painting remains unchanged; recording counts either stay fixed or are updated with a new scenario case.

### Phase 3 - Selection Brush

Current state: `Quick` grows along similar colour (`quick_select_at`), but there is no paint-to-select brush. Selection state is `SelectionMask` with add/subtract modes already used by other tools.

Design:
- Add a `SelectionBrush` tool to the tool enum and rail with icon/label.
- Pointer drag paints into a temporary selection buffer with configurable size, hardness/feather and add/subtract mode; Alt toggles subtract.
- On release, merge the painted buffer into the document selection as one history entry.
- No automatic edge snapping or hair refinement.

Acceptance:
- Brush over a flat area adds exactly the painted region to the selection; subtracting removes it.
- Marching ants update immediately after commit; undo restores the previous selection.
- Unit tests assert add, subtract and feather limits.

### Phase 4 - non-destructive filter stack

Current state: 30 filter specs apply destructively to active-layer pixels via `apply_filter_spec`. Smart objects store an embedded source and render into a grid, but have no editable filter stack.

Design:
- Add a `filter_stack: Vec<FilterRecipe>` field to layer state, where a recipe stores a filter spec id, its Amount and an enabled flag.
- The Filters dock gets an **Add to stack** action and a small stacked list with enable checkbox, up/down reorder and remove.
- Rendering composites each enabled filter in order onto a temporary grid for display/export; the underlying layer pixels are untouched until the user chooses **Bake Filters**.
- Keep this distinct from the existing one-shot **Apply** button, which remains destructive.
- No Smart Filter masking, no mask painting on filter entries, no third-party plug-ins.

Acceptance:
- Enabling/disabling/reordering recipes changes the rendered composite without changing stored pixels.
- Bake applies the same recipes in order as one undoable command.
- PSD export either writes the stack semantically or flattens it and reports that honestly; never silently claim semantic parity.

### Phase 5 - panel and model quick wins

- **Histogram**: extend the current 32-bin luminance dock to per-channel RGB plus luma with clipping indicators. Sampling stays bounded so repaint cost is stable.
- **Info**: replace static canvas/layer/zoom/selection text with live pointer position, colour under pointer, and selection extent; keep the existing fields.
- **Fill Layers**: add **Layer > New Fill Layer** with Solid, Gradient and Pattern kinds. Reuse existing gradient and pattern engines; store an editable recipe on the layer and render it into the composite. Unsupported fills flatten on PSD export with an explicit note.

Acceptance:
- Histogram channel tabs update without layout flicker and show clipped pixel counts.
- Info readouts track the pointer and clear on canvas leave.
- Fill layers render, can be hidden/reordered/deleted, and survive project save/load; PSD export behaviour is documented.

### Phase 6 - closeout

- Update `docs/PHOTOSHOP-NATIVE-PARITY.md` row statuses only where a test proves the behaviour; partial rows keep their limits.
- Append one ADR per shipped phase to `rust/DECISIONS.md`, `rust/HANDOFF.md` and `rust/MAP.md`.
- Run full main gates, worktree replay/lift, then rebuild native Windows and Linux artefacts and swap the release folder.
- Report final hashes and the remaining deferred items (macOS, signing, cloud/AI, ML selection, paths, colour modes, automation).

## Verification per phase

1. Focused Rust tests for the changed unit; UI state tests live in `main.rs` where that is the established pattern.
2. Parity probe against TS/WASM when the engine op already exists; byte-identical transcripts where deterministic.
3. Full Free Transform introduces canonical engine ops: add one scenario case per mode, mirror them in `engine-scenario.ts` without touching protected files, and update the documented counts to the new totals when they land.
4. Full gates: `node scripts/ci.mjs`, `cargo fmt --all -- --check`, `cargo test --workspace --all-targets --manifest-path rust/Cargo.toml`, clippy with `-D warnings`, `node rust/guazzo-wasm/test-engine.cjs`, `node rust/guazzo-wasm/conformance.mjs`.
5. Worktree: build front door, 87/87 (or updated count) replay at 0.0% fallback, `app lift` all checks green.
6. Release: checksums verify, ZIP verifyArchive passes, Linux tar executable bit intact and binary fails only on missing display.

## Risks and mitigations

- **Transform complexity**: full projective/skew/warp math is the largest technical risk and spans core, TS oracle, WASM and UI. Mitigation: land and test each core op with canonical scenarios before wiring its handles; keep Puppet Warp and content-aware scale out of scope.
- **Layer model growth**: filter stacks and fill layers touch save/load/PSD. Mitigation: keep recipes simple, add one case per new layer kind, and flatten with a reported limit where PSD cannot represent it.
- **Selection brush performance**: painting selection masks every pointer move can stutter. Mitigation: paint into a small temp buffer and merge once on release, mirroring the text-preview caching approach.
- **Release churn**: refreshing after each phase wastes time. Mitigation: one refresh at the end of the sprint, with gates after each phase.

## Decisions made by the author

- Scope is approach A: six phases, no ML/cloud/colour-mode work in this sprint.
- User chose full Free Transform early: Phase 1 includes scale, rotate, skew, distort, perspective, bounded grid Warp, selected-content transforms and smart-object placement transforms. Puppet Warp and Content-Aware Scale stay out of scope.
- The filter stack is a bounded non-destructive recipe list, not full Photoshop Smart Filters with maskable entries.
- Fill Layers are added because they are a visible `N` row and reuse existing engines; Save/Load Selection, Channels and Paths are deferred because they need a channel/path model.
- All touched files remain LF/no-BOM; no commits or pushes without an explicit user request.

## Builder check resolutions

A fresh reviewer raised four scope questions. Two were answered from the project record, one was settled as an author call, and the transform-depth question was decided by the user: full Free Transform early.

1. **Protected files / TS oracle (answered).** The protected eight are `scripts/pins.mjs`, `scripts/ui-smoke.mjs`, `src/engine/tests/move.test.ts`, `src/engine/transform.ts`, `src/main.ts`, `src/ui/layerspanel.ts`, `src/ui/tabs.ts`, `src/ui/tests/layerspanel-tree.test.ts`. `engine-scenario.ts` and `scripts/engine-cli.mjs` are **not** protected and were edited in earlier ADRs, so TS/oracle changes for new canonical engine ops are permitted. Authoritative counts remain 87 app / 88 unit; update them only when a new canonical op is added. Native-only UI features (selection brush, panel readouts, filter stack UI) may leave counts fixed.
2. **Filter stack placement (author call).** The stack lives in core `Layer` state so it serializes in project JSON. Each recipe applies to the full layer bbox; existing layer mask, opacity, blend and effects then compose as today. On-screen preview must be byte-identical to **Bake Filters**. PSD export flattens unsupported stacks with an explicit note. Per-recipe masks are out of scope.
3. **Smart objects in Phase 1 (user decision).** Full Free Transform edits a stored placement transform on smart objects instead of resampling the embedded source. Placement becomes core layer state; PSD export flattens or approximates it with a noted limit.
4. **Transform depth and selection semantics (user decision).** The user rejected the affine-only proposal and chose full Free Transform early. Phase 1 therefore includes projective/skew/warp engine work, selected-content transforms when a selection is active, and smart-object placement transforms. Protected `src/engine/transform.ts` remains untouched; TS oracle coverage is added in `engine-scenario.ts` and a new non-protected helper module.

## Left to the builder

- Exact handle hit-testing radii and UX constants, chosen to match the existing canvas overlay style.
- Engine-op choice is resolved: full Free Transform adds core ops mirrored in non-protected TS helpers; bake reuses the existing core `bake_layer_mask`.
- Concrete test names and scenario JSON file names, following the existing `rust/app-scenarios/` convention.
- Minor ordering of phases 2-5 if a dependency appears during implementation; phase 1 and closeout stay fixed.

## Implementation note - Phase 1A

Phase 1A landed as a new `rust/guazzo-core/src/full_transform.rs` module rather than editing `TransformSpec` in place, so all existing callers and protected TypeScript files stay untouched. It defines `FullTransformSpec`, `WarpSpec`, `SmartPlacement`, projective/skew/warp grid ops, `transform_layer_full`, `transform_selection` and `transform_smart_placement`. `SmartPlacement` is defined but not yet wired into `SmartSource` serialization; that belongs to Phase 1C. Five focused Rust tests pass and the core library has 368 tests. Scenario/oracle/WASM/CLI work remains Phase 1B, so recording counts stay 87 app / 88 unit.

Phase 1B note: WASM/oracle/CLI/scenario-rs routes for full_transform and full_transform_selection are green. A tile-aligned bbox mismatch in the TS selection helper was fixed by passing the selection bbox explicitly. Counts 90 app / 91 unit, 90/90 replay, 0.0 % (0/90), gate 91/91.

Implementation note (Phase 1C): Phase 1C adds `Tool::Transform` to the egui app with a live keyed raster preview, transformed quad, corner/edge/rotate handles, reference dot and warp grid. The options bar exposes width/height scale, Keep Aspect, angle, skew X/Y, four perspective pulls, Warp toggle/grid/Bulge-Pinch-Wave/Reset, reference point and X/Y, Apply and Cancel. Pointer-up ends a handle drag; Enter or Apply commits one undo entry, Escape cancels. Selection-active transforms route through `transform_selection`; smart objects store a `SmartPlacement` matrix on core `Layer` and serialize it only when present. Smart rendering re-renders the untouched source at the current footprint and applies `transform_grid_full` to a temporary grid; repeated projective/rotated transforms are approximated because the footprint is axis-aligned, and that limit is documented. Six focused native tests cover commit/cancel, selection gating, reference point/Keep Aspect, smart placement and handle/warp math. Clippy findings in the new code were fixed at lines 4310/4452/4466/12849. Full gates green: CI 81 files / 826 tests, fmt 0, workspace tests 0, clippy 0, wasm engine smoke 0, conformance 79/79; scenario-rs gate 91/91 and app replay 90/90 original plus facade. Counts unchanged: 90 app / 91 unit cases, 0.0% (0/90) fallback. Protected TS files were not touched. Per the approved plan the release folder is refreshed only after Phase 6; no commits or pushes.

## Implementation note - Phase 2 (2026-11-30)

Phase 2 completed: Layer > Mask submenu, validated Add Mask from Selection, Apply/Bake with one undo entry, MASK row badge, four focused tests. Counts unchanged 90 app / 91 unit; full gates and app harness green. Release refresh deferred to Phase 6 per the approved plan.

Phase 3 implementation note (ADR-180): Selection Brush added in `rust/guazzo-app/src/main.rs` with add/subtract, shared brush controls, one-entry undo and four focused tests. Counts unchanged 90 app / 91 unit, gate 91/91, no count or release change.

Phase 4 implementation note (2026-11-30): core `FilterRecipe` + shared `filter_stack` dispatcher, preview/bake byte identity via a temporary full-grid clone, Filters-dock stack controls, optional `filterStack` serialization, and PSD flatten fallback with a note. ADR-181; counts unchanged 90/91.

Phase 5 implemented: Phase 5 of the parity sprint adds per-channel RGB plus luma histogram bins and true black/white clip counts to the native Histogram dock, all in one bounded sampling pass over the shared composite. The Info dock now tracks pointer position, samples the colour under the pointer and reports selection extent, while keeping its canvas/layer/zoom/tool fields. A bounded New Fill Layer dialog creates editable Solid, Gradient and Pattern recipes through the existing core `add_fill_layer` with one undo entry. Four focused Rust tests cover histogram sampling, pointer tracking/clearing, fill-layer undo and recipe round-trip (bin tests 96 passed). Full gates green: CI 81 files / 826 tests, fmt, workspace tests, clippy, wasm smoke, conformance 79/79, scenario gate 91/91, app replay 90/90 original and facade. Counts unchanged: 90 app / 91 unit cases, 0.0% (0/90). No protected files were edited; no release refresh until Phase 6.

Phase 6 implemented: Phase 6 closed the high-value core sprint. MAIN to linked worktree sync passed: front-door build 0, 90/90 cases at 0.0% (0/90) fallback, and `app lift` all checks green on the lifted pure-Rust binary. The unsigned 1.18.14 release folder was refreshed at `D:\Downloads\Guazzo-v1.18.14`: native Windows exe sha256 4a3042bd89b37226e1007487ea3f1d9c1d0a6909151c43d5493cd2c1b0a01668, Linux tar sha256 23c80e5cd8db1cd0130a916711b5c6c0b93ac3eeb19ec865f83fc8fc84eef440, WebView2 ZIP unchanged eefaa8260f17d23da38ac9fa9aec69f7b7f21f9010dccefe122c98477a958639, app-single.html unchanged fe9b53cdd468033ec1fb5baf1fe5ec0af3a1a848bd99e105ac396071ed183b34. Both checksum files verify, ZIP `verifyArchive` passed, Linux tar preserves executable bit and the binary starts but exits only on missing WAYLAND/DISPLAY. Recording counts unchanged: 90 app / 91 unit cases, 90/90 replay, 0.0% (0/90), gate 91/91. No commits or pushes; macOS bundle and signing remain deferred under ADR-071.
