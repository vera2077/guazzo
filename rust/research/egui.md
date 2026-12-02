# egui / eframe 0.32.x for Guazzo-native

Researched against **egui 0.32.3 / eframe 0.32.3** (eframe published 2025-09-12, MSRV 1.85, edition 2024 — https://crates.io/crates/eframe/0.32.3). **Version drift:** 0.37.0 shipped 2026-10-15 (MSRV 1.95) after 0.33–0.36 (https://crates.io/crates/egui), so 0.32 is ~14 months old. Pin `=0.32.3` for the spike, then make an explicit call to freeze on 0.32 or rebase to 0.37 before 1.0. Every API below is 0.32 unless marked.

## 1. Fitness for the Guazzo UI

### Canvas, zoom, pan
- All drawing is `Painter`: `ui.allocate_painter(size, Sense::click_and_drag())`, then `painter.image(tex_id, rect, uv, tint)`; `painter.with_clip_rect(rect)` clips the canvas viewport; everything becomes `Shape`s appended to the frame and tessellated by the backend (https://docs.rs/egui/0.32.3/egui/struct.Painter.html).
- Pan = `response.drag_delta()` in points; zoom = `ctx.input(|i| i.zoom_delta())` (pinch/ctrl-wheel) plus `i.smooth_scroll_delta`. Photoshop's wheel=scroll, alt+wheel=zoom convention is not egui's default — remap it yourself.
- No scene graph, no pixel picking: you own the screen↔image transform and invert it for clicks (`response.hover_pos()` is in points).
- Painting is immediate: the canvas quad is re-emitted every frame (2 triangles, trivial); the frame's *other* widgets are the cost (§4).

### Textures: large RGBA, partial updates, nearest zoom
- Create `ctx.load_texture(name, ColorImage, TextureOptions) -> TextureHandle`; update whole `handle.set(image, options)`, or a dirty rect `handle.set_partial([x, y], image, options)` (https://docs.rs/egui/0.32.3/egui/struct.TextureHandle.html).
- Internals: `TextureManager` queues `TexturesDelta { set: Vec<(TextureId, ImageDelta)>, free }`; a full `set` discards already-queued deltas for that texture; partial deltas are bounds-checked by `debug_assert` ("Partial texture update is outside the bounds of texture …") (https://github.com/emilk/egui/blob/0.32.0/crates/epaint/src/textures.rs). One queued delta = one `write_texture`, so **coalesce dirty rects into one rect per frame**.
- Max size: `RawInput::max_texture_side` is the backend limit ("This corresponds to GL_MAX_TEXTURE_SIZE"), with a portable fallback of **2048** when the backend reports nothing (https://github.com/emilk/egui/blob/0.32.0/crates/egui/src/data/input.rs). the wgpu path fills it from `device.limits().max_texture_dimension_2d` via `egui_wgpu::winit::Painter::max_texture_side` (https://github.com/emilk/egui/blob/0.32.0/crates/egui-wgpu/src/winit.rs#L257-L261); wgpu's default `max_texture_dimension_2d` is **8192** (https://docs.rs/wgpu/25.0.0/wgpu/struct.Limits.html). Canvases > 8192 need tiling; do not rely on 16384.
- 8-bit specifics: egui textures are RGBA (`ColorImage`). Either expand the palette on the CPU (4× bytes and bandwidth) or keep an index texture + 256×1 palette texture and do the lookup in a custom wgpu callback (§4).
- Nearest zoom: `TextureOptions { magnification: Nearest, minification: Linear, wrap_mode: ClampToEdge, mipmap_mode: None }` — NEAREST magnification keeps pixels crisp; LINEAR minification avoids shimmer when zoomed out; mipmaps exist but are backend-conditional ("may not be available on all backends") (textures.rs).
- 0.32 moved texture filtering into gamma space (#7311, https://github.com/emilk/egui/releases/tag/0.32.0). For colour-exact canvas output, verify against the current WebView2 build and prefer the callback path.

### Panels and the right dock
- Layout is a fixed call-order stack, not docking: `TopBottomPanel::top("options")`, `SidePanel::left("tools")`, `SidePanel::right("dock").resizable(true)`, `CentralPanel` for the canvas — the demo is the idiom (https://github.com/emilk/egui/blob/0.32.0/crates/egui_demo_lib/src/demo/panels.rs).
- Collapsible sections = `CollapsingHeader` (same demo). Tabs = no widget; a `SelectableLabel` row + switched content.
- **No drag-out, floating or re-docking panels.** `egui_dock` (community, tabbed docking) is the substitute (https://crates.io/crates/egui_dock); third-party API risk to price in.
- Panel widths are pointer-resizable; persist them yourself — `eframe`'s `persistence` feature only serializes egui memory (https://crates.io/crates/eframe/0.32.3).

### Menus, context menus, modals
- 0.32 rebuilt menus on the new `Popup` API: `MenuButton`, `SubMenuButton`, `PopupCloseBehavior`; menus close on click by default; `egui::menu` is deprecated (https://github.com/emilk/egui/releases/tag/0.32.0).
- **No native OS menu bar** — still open, #3411 (https://github.com/emilk/egui/issues/3411). macOS gets an in-window menu bar, off-HIG; fixing it means dropping `eframe::run_native` for a hand-rolled `egui-winit` loop plus `muda` (https://github.com/tauri-apps/muda).
- Context menus: `response.context_menu(|ui| …)` (https://docs.rs/egui/0.32.3/egui/response/struct.Response.html#method.context_menu).
- Modal: `egui::Modal` dims and blocks the background (demo https://github.com/emilk/egui/blob/0.32.0/crates/egui_demo_lib/src/demo/modals.rs); focus trapping and Esc are manual.

### Keyboard, DnD, clipboard, file dialogs
- Shortcuts: `KeyboardShortcut { modifiers, logical_key }` + `InputState::consume_shortcut`; `Modifiers::COMMAND` is ⌘ on macOS, Ctrl elsewhere; `matches_logically` vs `matches_exact` matters for non-US layouts (https://github.com/emilk/egui/blob/0.32.0/crates/egui/src/data/input.rs).
- Single-key tool shortcuts (V/B/M) fire while a `TextEdit` has focus unless gated on `ctx.wants_keyboard_input()`; `EventFilter` decides whether a widget swallows Tab/arrows/Escape (input.rs).
- OS drag-and-drop: `RawInput::dropped_files` / `hovered_files`, each with `path: Option<PathBuf>` + `mime`; on Windows the list is empty if DnD was disabled on the `ViewportBuilder` (input.rs). Internal drags use payloads (`Response::dnd_set_drag_payload`, `dnd_release_payload`).
- Clipboard: only `Event::Copy | Cut | Paste(String)` — **text**, no image or HTML MIME (input.rs); image paste is open #2108 (https://github.com/emilk/egui/issues/2108). Use `arboard` for image clipboard (https://docs.rs/arboard/latest/arboard/).
- File dialogs: none built in; `rfd` (https://docs.rs/rfd/latest/rfd/). A blocking `FileDialog` stops egui repaints while the OS dialog runs — use `AsyncFileDialog` + channel.

## 2. Text: what `TextEdit` can and cannot do

- `TextEdit` is a **plain-text** widget: `text: &mut dyn TextBuffer`, one `font_selection`, one `text_color` for the entire widget (https://github.com/emilk/egui/blob/0.32.0/crates/egui/src/widgets/text_edit/builder.rs).
- Rich *display* is possible via the `layouter` hook: return `Arc<Galley>` built from a `LayoutJob` with per-range `TextFormat` (font, size, colour, background, underline, strikethrough, italics, letter spacing). That is the syntax-highlighting path; it is called at least once per frame and the docs "strongly suggest that you cache" (builder.rs; demo https://github.com/emilk/egui/blob/0.32.0/crates/egui_demo_lib/src/demo/code_editor.rs).
- The *edit* model stays plain: typing/paste does `delete_selected` + `insert_text_at`; undo stores `(CCursorRange, String)` and restores with `replace_with`; IME preedit is inserted into the buffer (builder.rs). So spans are display-only, must be remapped after every edit, and are destroyed by paste/undo.
- Cursor/selection are char indices (`CCursor`) into the galley; grapheme-aware arrow navigation only landed in 0.32 (#5812, release notes). There are no per-run styling commands, no rich-text clipboard, no `contenteditable`-style child nodes, no spell-check/autocorrect hooks.
- IME is per-widget and hand-rolled: preedit is inline, key repeat/Backspace/arrows are stripped while composing (`remove_ime_incompatible_events`), and the candidate window is placed from the widget's IME output rect (builder.rs). Per-OS evidence: broken when cursor ≠ 0 on every platform (#7906), Windows Sogou candidate window misplaced (#3463, closed), X11+Fcitx5 preedit never shown (#7975), macOS Korean hanja candidate window (#7974), macOS Character Viewer unsupported (#2359); CJK Enter-newline fixed (#7876).
- **Conclusion:** a Photoshop-shaped rich-text tool (per-run font/size/colour, mixed selection, IME, undo, style-at-caret) cannot be built on `TextEdit`. Options: (a) custom editor on `cosmic-text` (Buffer + Attrs spans, shaping, bidi, font fallback, `Editor` actions — https://github.com/pop-os/cosmic-text) or `parley` (layout + `PlainEditor`; rich spans are your problem — https://github.com/linebender/parley). Both are layout engines, not editors: caret, selection painting, hit-testing, IME, undo, clipboard are yours — 4–8 eng-weeks for a defensible v1. (b) Sidestep: the editing surface is a plain `TextEdit` (or a custom caret loop) over one text layer, with the options bar applying to the whole layer, and the result rasterized into the 8-bit canvas. (b) is what an 8-bit editor actually needs.

## 3. HiDPI, multi-window, native menus, accessibility, theming

- DPI: egui works in points; `pixels_per_point = zoom_factor × native_pixels_per_point`, and `ViewportInfo::native_pixels_per_point` is optional (input.rs). Round the canvas rect to whole device pixels before `painter.image` or pixel-art edges blur. egui's zoom factor is separate from OS DPI and has a first-frame bug with bogus 10000×10000 rects when set in the app creator (#8829, https://github.com/emilk/egui/issues/8829).
- Multi-window: `ViewportBuilder` + `ctx.show_viewport_immediate` / `show_viewport_deferred`; immediate viewports are native-only and are the right tool for a second document window. Rough edges are tracked in #3556 (https://github.com/emilk/egui/issues/3556).
- Native menus: none (§1). A real macOS global menu bar means owning the winit event loop (`egui-winit` + `muda`), not `eframe::run_native`.
- Accessibility: `accesskit` is in eframe's default features (`accesskit = ["egui/accesskit", "egui-winit/accesskit"]`, https://crates.io/crates/eframe/0.32.3); AccessKit ships adapters for UIA (Windows), NSAccessibility (macOS) and AT-SPI (Linux) (https://github.com/AccessKit/accesskit). But a painted canvas is opaque unless you attach widget info and a label, and AccessKit's adapters "don't yet support rich text or hypertext" — the text tool is invisible to AT by construction. egui gives roles/labels/focus, not a Photoshop-grade tree.
- Theming to dark/dense: `Visuals::dark()` + `Style::spacing` (item spacing, button padding, interact size) + per-widget `Frame`s. No CSS, cascade or design tokens (#3284, https://github.com/emilk/egui/issues/3284), so density is hand-tuned; dark is the well-trodden path, matching Guazzo's exact greys is the work.

## 4. Performance model

- Repaint policy: eframe repaints when egui asks — input, animations, explicit `ctx.request_repaint()` (https://docs.rs/eframe/0.32.3/eframe/). Idle cost ≈ 0. Any continuous effect (brush cursor, marching ants, live histogram) forces a **full UI rebuild + tessellation + present** at that rate.
- Immediate mode means all panel code runs on every repaint; cost scales with widget count, not pixels. Virtualize layer/history rows (`ScrollArea::show_rows`) and cache layer thumbnails as textures, or a 200-layer document costs more than the canvas.
- Upload math: 4096² RGBA8 = 64 MiB; a full `set` per stroke is a 64 MiB copy+upload, and 60 Hz of that is 3.8 GiB/s — impossible. A 64×64 dirty rect is 16 KiB. This is the entire argument for `set_partial`.
- `TexturesDelta.set` is a `Vec`, so K partials = K `write_texture` calls (textures.rs); merge them per frame or move painting to the GPU.
- Use an `egui_wgpu::Callback` when you need palette/dither/blend shaders, colour-exact output, GPU layer compositing, or want strokes rendered into a persistent texture (record an offscreen pass in `CallbackTrait::prepare`, sample it in `paint`) (https://docs.rs/egui-wgpu/0.32.3/egui_wgpu/trait.CallbackTrait.html). It requires the `wgpu` feature: eframe's default renderer is glow (`default = ["accesskit", "default_fonts", "glow", …]`), so set `NativeOptions { renderer: Renderer::Wgpu, .. }` (https://docs.rs/eframe/0.32.3/eframe/enum.Renderer.html).
- A callback does **not** stop the rest of the UI from rebuilding; it only removes CPU work and upload for the canvas. If continuous canvas animation is core, profile the panel rebuild first (#7761 tracks wgpu-backend performance, https://github.com/emilk/egui/issues/7761).
- Headless pixel tests: `egui_kittest` (https://crates.io/crates/egui_kittest) runs the UI without a window — useful for the metrics traps in §7.

## 5. Cross-platform maturity and packaging

- One binary, no runtime; underneath are winit + glutin (glow) or wgpu (https://docs.rs/winit/0.30/winit/). Linux needs X11/Wayland dev libs at build time; eframe's `x11`/`wayland` features are default-on (https://crates.io/crates/eframe/0.32.3).
- Windows: MSI via `cargo-wix` (https://github.com/volks73/cargo-wix) or NSIS; sign with `signtool` (https://learn.microsoft.com/en-us/windows/win32/seccrypto/signtool). SmartScreen reputation still has to be earned or bought (EV cert / Azure Trusted Signing).
- macOS: `cargo-bundle` wraps the binary in an `.app` ("Wrap rust executables in OS-specific app bundles", https://github.com/burtonageo/cargo-bundle); sign with Developer ID, notarize with `notarytool`, staple, hardened runtime on (https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution). Universal binary = two builds + `lipo`.
- Linux: `.deb` via `cargo-deb` (https://github.com/kornelski/cargo-deb); AppImage via `linuxdeploy`/`appimagetool` (https://docs.appimage.org/packaging-guide/index.html); Flatpak needs portal-aware dialogs (`rfd`'s xdg-portal backend).
- This is three per-OS CI jobs you own. Nothing is harder than the Tauri bundler Guazzo already uses, but it is not free.

## 6. Comparison for this exact workload

| | egui 0.32 / 0.37 | iced 0.13 | Slint 1.x | gpui 0.2 |
|---|---|---|---|---|
| Model | immediate mode, per-frame UI | Elm/retained (`update`/`view`) | declarative `.slint` DSL, retained | hybrid retained/immediate |
| Canvas | `Painter` + textures + wgpu callback | `canvas` draw list + `Cache`; `shader` widget for wgpu | `Image` from pixel buffers; no documented custom-GPU hook | `canvas()` element + custom `Element`s |
| Text editing | plain `TextEdit`, display-only styling | plain `text_editor` (cosmic-text); `rich_text`/`markdown` display-only | `TextEdit` multi-line, plain | Zed's own text stack (strongest shaping) |
| Dock/tabs | panels only; `egui_dock` 3rd-party | `pane_grid` splits, no floating dock | basic; no docking | no public docking |
| Native menu bar | no (#3411 open) | no | no (custom chrome) | no |
| Multi-window | viewports (#3556 rough) | yes since 0.13 (`window::Id`) | yes | yes |
| Version reality | 0.32.3 (Sep 2025) → 0.37 (Oct 2026) | 0.13.0 2024-09-18 (https://github.com/iced-rs/iced/releases/tag/0.13.0) | 1.x stable, 3-way licence | 0.2.2 2025-10-22, pre-1.0, yanked republishes |
| Main risk | text tool, visual polish | architecture mismatch for a tool app; sparse canvas ergonomics | canvas-centric pro app is off its path; licence disclosure | stability/docs ("read the Zed source") |

- **iced 0.13** is a real alternative: retained state suits a document editor, `canvas` is capable, `text_editor` is plain (https://docs.rs/iced/0.13.1/iced/widget/text_editor/index.html), `pane_grid` gives splits but not Photoshop docking, and `shader` gives custom wgpu (https://docs.rs/iced/0.13.1/iced/widget/shader/index.html). Its cost for Guazzo is plumbing every tool interaction through messages and writing canvas interaction by hand — same as every candidate.
- **Slint 1.x** is excellent for forms/embedded and wrong-shaped here: the pixel canvas is `Image` (immutable buffers), there is no documented custom-GPU hook, and the licence is GPLv3 / royalty-free-with-attribution / commercial for proprietary desktop (https://github.com/slint-ui/slint/blob/master/LICENSE.md). The attribution requirement is a product decision, not a detail.
- **gpui 0.2** has the best text stack of the four (Zed's editor) and a hybrid element model, but it is pre-1.0 with breaking changes and republishes (0.2.0 → 0.2.2 in 13 days, both yanked then un-yanked, https://crates.io/crates/gpui); its README says the way to learn it is "read the Zed source code" (https://github.com/zed-industries/zed/blob/main/crates/gpui/README.md). Adopting it means tracking a fast-moving internal framework.
- **Least risky: egui**, narrowly over iced. Every primitive Guazzo needs except rich text is documented, stable in 0.32 and exercised by the demo suite; the one hard gap is local and equally present in iced/Slint. iced is the better choice only if the team explicitly wants retained, message-driven state and is willing to build canvas interaction and docking from scratch.

## 7. Semantic traps vs the DOM/canvas build

- **Text metrics:** no browser text shaper. `Galley` layout, hinting and pixel rounding differ from Canvas2D/WebView2, so any text baked into the 8-bit image will not match old screenshots; golden tests must be re-baselined (metrics come from `epaint::text`, https://docs.rs/epaint/0.32.3/epaint/text/struct.LayoutJob.html).
- **Scroll physics:** egui does its own smoothing (`smooth_scroll_delta`), has no OS inertia/over-scroll, and touchpad speed is not user-adjustable (#5342, https://github.com/emilk/egui/issues/5342). Wheel units differ (`Line`/`Point`/`Pixel`); remap deliberately.
- **Focus:** focus is per-frame and identity-based; a widget that disappears loses focus silently (`Memory::request_focus`). Tab order is creation order; there is no DOM-style tabindex.
- **Shortcuts:** no global dispatcher — precedence is call order plus `consume_shortcut`, and a focused `TextEdit` eats keys first. Single-key tool shortcuts need `wants_keyboard_input()` gating; IME composition can swallow keys entirely.
- **IME:** preedit is inserted into the buffer, not surfaced as separate composition events; there is no per-run composition. Placement of the candidate window is manual and broken in the open cases in §2.
- **Clipboard MIME:** `Paste(String)` is plain text only; no `text/html`, no `image/png`. Copying rich text from a browser yields text you must re-style yourself; images need `arboard`, and on Wayland it needs the `wayland-data-control` feature and a compositor that supports it (https://docs.rs/arboard/latest/arboard/).
- **DPI:** points vs pixels, live `pixels_per_point` changes when a window crosses monitors, and egui's zoom factor multiplies in (#8829). Device-pixel rounding for 1px grid lines and canvas rects is on you.
- **Hit-testing/z-order:** overlays are explicit (`Area`, `Window`, `Popup`); overlapping widgets in one layer can both respond unless sense/interact is ordered. There is no `pointer-events: none`.
- **Drag-and-drop:** OS drops give paths, not `DataTransfer` promises; there is no drag image, and drop position precision is the pointer. Internal drags are payloads you define and clean up.
- **Modality:** a native file dialog blocks the thread; egui keeps painting the last frame. Async + repaint request, or the app looks hung.

## Verdict

- **~80% of Guazzo maps cleanly:** canvas via `Painter` + textures (partial updates, NEAREST magnification), panels/dock via `SidePanel`+`CollapsingHeader`, menus/context menus/modals, shortcuts, tabs-as-selectable-labels, DnD, viewports.
- **The missing 20% is real:** rich text is display-only in `TextEdit`; no native menu bar (#3411); no floating/drag docking; accessibility is basic and cannot see rich text; colour-exact canvas work needs a wgpu callback.
- **Cost/schedule risk concentrates in text.** Everything else is a known quantity in egui; the text tool is 4–8 eng-weeks minimum and is the one place where "buy vs build" has no buy option.
- **Version risk is manageable but must be decided now:** 0.32.3 is 14 months behind 0.37 (MSRV 1.95). Pin exactly for the spike; choose freeze-on-0.32 or rebase-to-0.37 before writing the text editor, because that API is the most churn-prone.
- **Least risky of the four for this workload:** egui, narrowly over iced 0.13; Slint is licence/canvas-wrong for a pro image editor, gpui is stability-wrong for a product.

## Prototype first (the 3 riskiest unknowns)

1. **Canvas at scale, on all three OSes:** 4096² (and 8192²) indexed/RGBA image, 800% NEAREST zoom, 64×64 dirty-rect `set_partial` per stroke, `pixels_per_point` rounding, and a 200-layer list beside it. Measure frame time and upload bytes at 60 Hz; decide CPU palette-expand vs R8+palette wgpu callback (https://docs.rs/egui-wgpu/0.32.3/egui_wgpu/trait.CallbackTrait.html).
2. **Rich text with IME on Windows/macOS/Linux:** per-run font/size/colour over a span model built on cosmic-text, driving a `TextEdit` layouter for display and a custom caret/selection for editing. Reproduce the open IME bugs (#7906, #7975, #7974) before committing to the approach; the fallback is whole-layer styling + rasterize.
3. **Native chrome:** macOS global menu bar + a second document window. Compare eframe viewports vs a hand-rolled `egui-winit` loop with `muda`; also check focus, Cmd shortcuts and close-vs-quit on macOS (https://github.com/tauri-apps/muda).
