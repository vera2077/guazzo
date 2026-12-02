# Guazzo native vs Photoshop - tool and function parity

Prepared 2026-11-30. Scope: the **native Rust/egui app** (`guazzo-app`, the `Guazzo-native-v1.18.14.exe` build), not the Tauri/WebView2 TypeScript app. Adobe basis: current Photoshop desktop **v28.0** (Nov 2026 release notes).

Status key: **Y** = equivalent for everyday use; **P** = partial / narrower implementation; **N** = not implemented; **O** = out of scope for an offline 8-bit sRGB native editor (cloud/AI/heavy specialist features are not counted as missing).

Guazzo native exposes **38 tool variants** (`rust/guazzo-app/src/main.rs:74-112`). Photoshop publishes dozens more when hidden groups, path editing, type variants, and specialist filters are counted. The overlap is strong on core raster editing and weak on non-destructive depth, automation, colour management, and cloud/AI.

## 1. Tool-by-tool parity

### Selection and move

| Photoshop tool | Guazzo native | Status | Notes |
|---|---|---|---|
| Move | Move | P | Drag moves the active unlocked pixel layer; no Photoshop-style auto-select/layer picking. |
| Rectangular Marquee | RectSelect | Y | Rectangle / Single Row / Single Column variants. |
| Elliptical Marquee | EllipseSelect | Y | |
| Lasso | Lasso | Y | Freehand polygon selection. |
| Polygonal Lasso | PolyLasso | Y | Click points, Enter/first point closes. |
| Magnetic Lasso | Magnetic | P | Snaps to edges on release with a radius; no continuous magnetic tracing. |
| Quick Selection | Quick | Y | Grows along similar colour; Alt subtracts. |
| Magic Wand | Wand | Y | Tolerance + contiguous. |
| Object Selection | - | N | Needs an ML subject model; not present offline. |
| Selection Brush | - | N | Quick brush is close but is a colour-grow selection, not a paint-to-select brush. |
| Refine Hair | Select and Mask refine | N | No hair-aware matting model. |
| Quick Mask | QM toggle | Y | Rubylith selection painting. |

### Crop, measure, annotate

| Photoshop tool | Guazzo native | Status | Notes |
|---|---|---|---|
| Crop | Crop | Y | Drag crop rect + Apply Crop. |
| Perspective Crop | Perspective | Y | Four-corner homography. |
| Content-Aware Crop | - | N | No content-aware fill engine. |
| Eyedropper | Eyedropper | Y | 1/3/5/11 px sample size. |
| Color Sampler | Sampler | Y | Four numbered swatches, session-only. |
| Ruler | Ruler | Y | Distance + angle readout. |
| Count | Count | Y | Numbered markers, session-only. |
| Note | Note | Y | Numbered note pins, session-only; not saved to the document. |
| Hand / Rotate View / Zoom tools | Middle-drag, wheel, Fit, Zoom In/Out | P | View controls exist but not as rail tools; no canvas rotation. |
| Slice / Slice Select | - | N | No web slicing workflow. |
| Frame | - | N | No placeholder/smart-object frame tool. |

### Paint, fill, retouch

| Photoshop tool | Guazzo native | Status | Notes |
|---|---|---|---|
| Brush | Brush | Y | Size/hardness/opacity/flow, tips, scatter, count, pressure, airbrush. |
| Pencil | Pencil | Y | Hard aliased dab. |
| Color Replacement | ColourReplace | P | Luma-preserving recolour, not Photoshop HSL swap. |
| Mixer Brush | Mixer | P | Wet mixing only; no bristle model. |
| History Brush / Art History Brush | - | N | Snapshot history exists, but painting from a state does not. |
| Gradient | Gradient | Y | Linear/radial, endpoint alphas, angle. |
| Paint Bucket | Fill | Y | Tolerance, contiguous, opacity. |
| Pattern Stamp | PatternStamp | Y | Checker/stripes/dots, tile + scale. |
| Eraser / Background Eraser / Magic Eraser | Eraser / BgErase / MagicErase | Y | All implemented. |
| Spot Healing Brush | Heal (spot mode) | P | Single spot model. |
| Healing Brush | - | N | No sampled-source brushing beyond spot heal. |
| Patch | Patch | P | Offset copy only; no content-aware patch. |
| Content-Aware Move / Remove | - | N | No content-aware engine. |
| Red Eye | RedEye | Y | |
| Clone Stamp | Clone | Y | Alt-click source, aligned option; no Clone Source panel. |
| Dodge / Burn / Sponge | Dodge / Burn / Sponge | Y | Mode/range/strength exposed. |
| Blur / Sharpen / Smudge | Blur / Sharpen / Smudge | Y | Focus/smudge dab engine. |
| Adjustment Brush | - | N | Local adjustment painting is absent; adjustments are layer/dialog based. |

### Vector, shape, type

| Photoshop tool | Guazzo native | Status | Notes |
|---|---|---|---|
| Pen | Pen | P | Anchors/curves and freeform collapse into selections; no persisted paths. |
| Curvature Pen | - | N | |
| Add/Delete/Convert Anchor, Path Selection, Direct Selection | - | N | No path point editor or Paths panel. |
| Rectangle / Ellipse / Line / Polygon / Star | Shape | Y | Kinds exposed with fill/stroke/width/sides/radius. |
| Rounded Rectangle | Shape (rounded) | Y | Radius slider. |
| Custom Shape | - | N | |
| Horizontal Type | Text | P | On-canvas box, move/resize/rotate, wrap, per-run styling, live preview. |
| Vertical Type / Type Mask / Type on Path | - | N | Horizontal rasterisation only. |
| Text warp / OpenType variable fonts / paragraph styles | - | N | |

### 3D / AR

| Photoshop | Guazzo native | Status | Notes |
|---|---|---|---|
| Legacy 3D / Substance 3D Viewer | - | O | Adobe removed legacy 3D in 2024 and discontinued the viewer bridge in 2025; not a current parity target. |

## 2. Tool options / control bar

| Control | Photoshop | Guazzo native | Status | Notes |
|---|---|---|---|---|
| Brush size/hardness/opacity/flow | Yes | Yes | Y | Size 1-256 logarithmic, hardness/opacity/flow 0-100. |
| Brush tip / dual tip / scatter / count / airbrush / pressure | Yes | Yes | P | Real controls; pressure uses touch force only, mouse stays neutral. Flow is inert for some retouch tools. |
| Tolerance / contiguous | Yes | Yes | Y | Wand, Fill, BgErase, ColourReplace. |
| Sample size | Yes | Yes | Y | Eyedropper/Sampler 1/3/5/11 px. |
| Gradient controls | Yes | Yes | Y | Type, from/to colours + alpha, angle. |
| Shape controls | Yes | Yes | Y | Kind, fill, stroke, width, sides, radius. |
| Text controls | Yes | Yes | P | Font, B/I/U/S, alignment, size, colour, wrap, per-run editor; no vertical/OpenType/paragraph styles. |
| Transform controls | Yes | Limited | N | No Free Transform reference point / scale / skew / warp controls. |
| Tool letter shortcuts | Yes | Display badges only | N | No single-key tool shortcuts in native app. |
| Customizable toolbar / saved presets | Yes | No | N | Rail is fixed 104 px / compact 52 px; tool options window is movable/resizable. |

Photoshop source: toolbar customization and painting tools overview (Adobe links in Sources).

## 3. Menus and commands

| Area | Photoshop | Guazzo native | Status | Main gaps |
|---|---|---|---|---|
| File | New/Open/Save/Save As/Revert/Place/Import/Export/Print/Scripts/Automate | New, tabs, Open, Save, Import image/PSD, Export PNG/JPEG/WebP/PSD, Quit | P | No Save As, Revert, Print, Recent, Place, cloud docs, scripts/automate; no native TIFF import command. |
| Edit | Undo/redo, Fade, Fill, Stroke, clipboard, Free Transform, Transform submenu, Define..., Purge, Preferences | Undo/redo, clipboard, Select All/Deselect/Invert/Delete | P | No Fade, Stroke, Free Transform, Define Brush/Pattern/Shape/Style, Purge, Preferences. |
| Select | All/Deselect/Reselect/Inverse, Colour Range, Subject/People/Sky, Select and Mask, Modify, Grow/Similar, Save/Load Selection | All/Deselect/Inverse, Modify (Expand/Contract/Feather/Smooth/Border), Grow, Similar, Colour Range, Refine, Quick Mask | P | No Reselect, Subject/People/Sky/Background, Save/Load Selection as channels, Make Work Path. |
| Image | Mode, Adjustments, Image/Canvas Size, Rotate, Crop/Trim, Duplicate, Apply Image/Calculations | Image Size, Canvas Size, rotate/flip, Crop to Selection, Trim | P | No 16/32-bit, CMYK/Lab/Indexed modes, Apply Image/Calculations, Duplicate. |
| Layer | New/group/adjustment/fill/smart object/relight, duplicate/delete, style, Smart Filters, masks, arrange/align, merge/flatten, clipping, comps, rasterize | Pixel/background layer, duplicate, merge, flatten, adjustment layers (17), effects, smart object convert/rasterize/replace, groups, delete/raise/lower, rasterize type, move into/out of group | P | No Fill Layer creation, Smart Filters, clipping masks, layer comps, align/distribute, relight, group opacity, Blend If. |
| Filter | Gallery, Blur Gallery, Camera Raw, Liquify, Vanishing Point, Lens Correction, warp families, Neural Filters, plug-ins | 30 grouped filter specs with one Amount each | P | No Filter/Blur Gallery, Smart Filters, Camera Raw, Liquify, specialist corrections, plug-ins. |
| View | Zoom/fit, rulers, guides, grid, smart guides, snapping, screen modes, proof colours, canvas rotation | Tab Overview, Fit, Zoom In/Out, wheel zoom, middle-drag pan | P | No guides/grid/snap/proofing/screen modes/rotate view. |
| Window | Dockable panels, workspace presets, arrange documents | Tabs + fixed dock stack + modal windows | P | No saved workspaces/dock rearrangement. |
| Help | Help/shortcuts/resources | Static labels only | N | |

## 4. Panels and workspace

| Photoshop panel/feature | Guazzo native | Status | Notes |
|---|---|---|---|
| Layers | Layers dock | P | Resizable dark card, nested groups, masks, effects, 27 blend modes, opacity, drag reorder/nest. No channel list, clipping/vector masks, layer comps, effect eye toggles, real thumbnails (centre-pixel swatch only). |
| History | History dock | P | Labels + jump-to-state. No snapshots or non-linear branching. |
| Navigator / Overview | Tab Overview modal | P | Cached thumbnails, not a live navigator proxy. |
| Properties / Adjustments / Tonal | Adjustments + Tonal + modal Adjust | P | Kind combo and sliders, live preview; no full Properties panel. |
| Histogram / Info | Histogram + Info docks | P | Histogram is luminance-only; Info is static canvas/layer/zoom/selection, no pointer colour or selection extent. |
| Colour / Swatches / Gradients / Patterns | FG/BG pickers; pattern controls in PatternStamp | P | Basic sRGB hex + pattern kind; no swatch library, gradient editor, style library. |
| Channels / Paths / Actions / Character / Paragraph / Brushes / Styles / Clone Source / Measurement Log / Libraries | - | N | No equivalents in native app. |
| Saved workspaces / dockable panels | - | N | Fixed dock stack and modal windows. |

## 5. Layer model and editing depth

| Capability | Photoshop | Guazzo native | Status | Notes |
|---|---|---|---|---|
| Blend modes | ~27 modes + groups | 27 modes | Y | Mode list comparable. |
| Advanced blending | Blend If, knockout, Pass Through groups | No | N | |
| Opacity vs Fill Opacity | Separate | Layer opacity only | P | |
| Groups | Nested, group masks, group transforms | Nested, drag reparent, move into/out | P | No group mask/opacity. |
| Layer masks | Pixel, vector, clipping, quick, channel, link/unlink, apply/delete | Attach/paint/delete pixel masks, Quick Mask, mask button | P | No native Apply/Bake, no new-from-selection, vector/clipping/group masks. |
| Smart Objects | Embedded/linked, repeated transforms, Smart Filters | Embedded SmartSource, convert/rasterize/replace | P | No linked files, no Smart Filters UI. |
| Layer styles | ~14 effects + global angle + preset styles | 8 families (shadow, stroke, glows, overlays, bevel) | P | Live, undoable, PSD round-trip; fewer families, no global light/preset styles. |
| Adjustment layers | Full catalogue, editable, maskable | 17 live recipes, 15 exported to PSD | P | |
| Fill layers | Solid/gradient/pattern | No native creation command | N | Gradient fill exists as a tool op, not a layer type in native UI. |
| Type layers | Live vector type, OpenType, styles | Rasterized recipe with live on-canvas editing | P | Per-run styling and PSD TySh export, but no vector text engine. |
| Non-destructive retouching | Sample all layers, ignore adjustments, Smart Filters | Destructive dabs on active layer | P | |

## 6. Selection, masking, transform, text

| Capability | Photoshop | Guazzo native | Status | Notes |
|---|---|---|---|---|
| Selection creation | Marquee/lasso/wand/quick/object/subject/sky/selection brush | Marquee/lasso/poly/magnetic/wand/quick/colour range | P | Strong manual set; no ML/automatic subject selection. |
| Selection modify | Border/Smooth/Expand/Contract/Feather/Grow/Similar/Save/Load | All except Save/Load as channels | P | |
| Select and Mask / Refine Hair | Dedicated workspace + hair matting | Refine dialog (radius/feather/in/out) | P | No hair model. |
| Transform | Free Transform, scale/rotate/skew/distort/perspective/warp/puppet/content-aware | Resize/canvas/rotate/flip/crop/perspective crop/move | P | No Free Transform or warp families. |
| Text | Point + paragraph, horizontal/vertical, type mask/path, OpenType, styles | Horizontal point/paragraph-style box, wrap, rotate, per-run styling | P | Good on-canvas UX; missing vertical/mask/path/warp/OpenType depth. |

## 7. Filters and adjustments

| Capability | Photoshop | Guazzo native | Status | Notes |
|---|---|---|---|---|
| Filter catalogue | 100+ filters across many families and galleries | 30 live specs (blur 5, sharpen 2, noise 3, distort 6, stylize 6, render 3, pixelate 2, other 3) | P | Native specs are Rust and selection-aware, but each has one Amount slider instead of Photoshop dialogs. |
| Filter Gallery families | Artistic/brush strokes/sketch/texture | - | N | |
| Blur Gallery / Lens / Field / Iris / Tilt-Shift | Yes | - | N | |
| Camera Raw / Liquify / Vanishing Point / Adaptive Wide Angle / Puppet Warp | Yes | - | N | |
| Smart Filters | Yes | - | N | |
| Adjustments | ~20-25 adjustment types including Levels/Curves/Equalize/Match Color/Shadow-Highlight | 17 kinds + Levels modal | P | Live recipes and destructive apply; no full catalogue. |
| Custom kernel | 5x5 Custom filter | - | N | |

## 8. File formats

| Format | Photoshop | Guazzo native | Status | Notes |
|---|---|---|---|---|
| PSD/PSB | Native, layer-preserving | PSD/PSB read, PSD write | P | Semantic round-trip; 15/17 adjustments exported, unsupported fills flatten. |
| PNG/JPEG | Read/write | Read/write | Y | Native JPEG export q92, alpha flattened. |
| WebP | Read/write lossy/lossless | Read, lossless write | P | |
| GIF/BMP | Read/write | Read only | N | No native export dialog. |
| TIFF | Read/write incl. BigTIFF | Decoder exists in core but no native import command; no write | N | |
| HEIC/HEIF, OpenEXR, PDF, DICOM, EPS, JPEG 2000, video/audio | Supported | No | N | |
| Project format | PSD/PSB/cloud docs | `.guazzo.json` plus autosave-v2 | O | Different native project model. |

## 9. Recorder / automation / ecosystem

| Capability | Photoshop | Guazzo native | Status | Notes |
|---|---|---|---|---|
| UI Actions | Record menu commands/dialogs/tool strokes, conditionals, button mode | - | N | Guazzo recording is engine-level, not UI macro recording. |
| Scripting / batch / droplets / Image Processor | Yes | - | N | |
| Plug-ins / Marketplace / Generator / Script Events | Yes | - | N | |
| Deterministic replay | Not a Photoshop feature | 87 app / 88 unit cases, 87/87 replay, 0% facade fallback, `app lift` to pure Rust | O | Guazzo-only engineering capability. |
| Tabs / autosave / overview | Document tabs + workspace | Tabs, autosave v2, Tab Overview modal, session annotations | O | Different but useful native additions. |

## 10. Cloud / AI features (not comparable offline)

These require Adobe account, network, or generative credits and are explicitly **out of scope** for the offline native editor: Generative Fill/Expand/Restyle, Generate Background/Similar/Upscale, Firefly and partner model pickers, AI Assistant, Relight, Neural Filters cloud processing, Creative Cloud Libraries, cloud documents/co-editing, Content Credentials. Content-Aware Fill/Move/Remove and Select Subject/People/Sky are not credit-generative but still need ML models Guazzo does not ship.

## 11. Highest-value gaps, in priority order

1. **Free Transform + warp/perspective/puppet warp** - the single largest editing gap.
2. **Layer model depth** - Fill Opacity, Blend If, clipping/vector/group masks, layer comps, align/distribute.
3. **Smart Objects + Smart Filters** - non-destructive filter stack and repeated lossless transforms.
4. **Automatic selection** - Select Subject/People/Sky, Select and Mask/Refine Hair.
5. **Retouch depth** - sampled Healing Brush, Clone Source panel, content-aware Patch/Move/Remove.
6. **Paths and vector type** - persisted paths, anchor editing, Curvature Pen, Paths panel, type on path.
7. **Text depth** - vertical type, type masks, OpenType variable fonts, paragraph/character styles.
8. **Filter/adjustment breadth** - Filter Gallery, Blur Gallery, Camera Raw, Liquify, full adjustment catalogue.
9. **Colour management and bit depth** - 16/32-bit, CMYK/Lab/Indexed, profiles, gamut proofing.
10. **Automation/workspace** - Actions, scripting, plugins, keyboard shortcuts, dockable panels/saved workspaces.
11. **Format breadth** - native TIFF/GIF/BMP export, HEIC/EXR/PDF, lossy WebP export.
12. **Panel completeness** - Channels, Properties, Character/Paragraph, Brushes, Styles, Clone Source, Measurement Log.

## 12. Guazzo-only advantages

- Pure Rust offline native app with no network code and a deterministic 8-bit sRGB tile engine.
- Engine-level recording/replay/lift to a pure Rust binary with byte-identical transcripts.
- Tabs, autosave v2, Tab Overview, and session-only annotations (Count/Ruler/Note/Sampler).
- Movable/resizable Tool options window, resizable Layers dock, hover-switching menus.
- 30 live Rust filters and 17 live adjustment recipes with selection awareness and undoable commits.

## Sources

Adobe official documentation used for the Photoshop side:

- Release notes / current version: https://helpx.adobe.com/photoshop/desktop/whats-new/photoshop-on-desktop-release-notes.html
- Selection tools: https://helpx.adobe.com/photoshop/desktop/make-selections/get-started-selections/selection-tools-overview.html
- Painting tools: https://helpx.adobe.com/photoshop/desktop/apply-painting-techniques/fill-objects-selections-layers/painting-tools-overview.html
- Retouch tools: https://helpx.adobe.com/photoshop/desktop/repair-retouch/remove-objects-fill-space/retouch-tools-overview.html
- Drawing tools: https://helpx.adobe.com/photoshop/desktop/draw-shapes-paths/create-shapes/drawing-tools-overview.html
- Type: https://helpx.adobe.com/photoshop/desktop/text-typography/get-started-with-text/add-text.html
- Layers panel: https://helpx.adobe.com/photoshop/desktop/create-manage-layers/get-started-layers/work-with-the-layers-panel.html
- Blend modes: https://helpx.adobe.com/photoshop/desktop/repair-retouch/adjust-light-tone/blending-mode-descriptions.html
- Layer masks: https://helpx.adobe.com/photoshop/desktop/create-masks/layer-masks/add-layer-masks.html
- Smart Objects: https://helpx.adobe.com/photoshop/desktop/create-manage-layers/smart-objects/smart-objects-overview-and-benefits.html
- Layer styles: https://helpx.adobe.com/photoshop/desktop/create-manage-layers/apply-layer-effects/layer-style-effects-and-options-overview.html
- Adjustment layers: https://helpx.adobe.com/photoshop/desktop/create-manage-layers/color-adjustment-fill-layers/adjustment-and-fill-layers-overview.html
- Filters: https://helpx.adobe.com/photoshop/desktop/effects-filters/get-started-with-filters/filters-overview.html and https://helpx.adobe.com/photoshop/desktop/effects-filters/blur-sharpen-filters/filter-effects-reference.html
- File formats: https://helpx.adobe.com/photoshop/desktop/save-and-export/export-files-to-different-formats/supported-file-formats-in-photoshop.html
- Actions: https://helpx.adobe.com/photoshop/desktop/automate-tasks/automation-settings-and-presets/actions-overview.html
- Generative AI: https://helpx.adobe.com/photoshop/desktop/generative-ai/generative-ai-features-overview.html
- Neural Filters: https://helpx.adobe.com/photoshop/desktop/effects-filters/neural-filters/overview-of-neural-filters.html
- Workspace: https://helpx.adobe.com/photoshop/desktop/get-started/learn-the-basics/workspace-overview.html
- Legacy 3D removal: https://helpx.adobe.com/photoshop/using/creating-3d-objects-animations-photoshop.html

Guazzo side: `rust/guazzo-app/src/main.rs` (tool enum 74-112, menus 7314-7659, panels 7837-8038), `rust/guazzo-app/src/text_tool.rs`, `rust/guazzo-core/src/*`, `rust/guazzo-format/src/*`, `rust/MAP.md`, `rust/HANDOFF.md`, `rust/DECISIONS.md`, and `docs/PHOTOSHOP-COVERAGE.md` (browser-app plan, used only as cross-check).