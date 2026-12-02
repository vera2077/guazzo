# Rust text stack for a native Guazzo port

Scope: replace the browser text pipeline (contenteditable + FontFace + canvas `fillText`/`measureText`) with Rust, keeping PSD `TySh` round-trip and pixel-level layer output. External claims cite primary sources; `app/src/...:line` cites this repo's current behaviour, which is the contract to reproduce.

## 0. What has to be reproduced (verified inventory)

| Behaviour | Current implementation | Port requirement |
| --- | --- | --- |
| Per-run style resolve | `app/src/engine/textruns.ts:9-41` — size `clamp(1,1000)`, colour channels `round`, CSS shorthand `italic? bold? Npx family` | same clamps; weight/italic booleans, no numeric weight today |
| Rich text from DOM | `app/src/main.ts:1410-1447` — B/STRONG, I/EM, U, S/DEL, `<font face>`, inline `fontFamily/fontWeight/fontStyle/textDecoration/fontSize/color` | span model with exactly these attributes |
| Editor overlay | `app/src/main.ts:1579-1628` — `div contenteditable`, `white-space:pre-wrap`, `padding:2px 3px`, Enter commits, Shift+Enter newline, browser undo while editing | caret/selection/IME owned by us, not a DOM |
| Measure + wrap | `app/src/main.ts:1931-1977` — canvas `measureText`, per-part `actualBoundingBoxAscent/Descent`, greedy token wrap, hard break by code point | same ascent/descent semantics, grapheme-safe hard break |
| Raster | `app/src/main.ts:1980-2049` — `gap = 0.2*size`, `y` starts at 1, `cw = ceil(max(boxW,maxW))+2`, underline `fillRect`, justify distributes slack | byte-identical mask widths/heights |
| Box model | `app/src/main.ts:1645-1774` — `w = wrap ?? w`, `h = boxH ?? h`, `minH = size*1.1`, handles `7/scale`, corners clear `boxH` | same wrap/boxH split, same hit geometry |
| PSD text in | `app/src/engine/psd.ts` — runs are UTF-16 lengths, `\r`/`\r\n`/`\n` all break, family name + fauxBold/fauxItalic, transform must be identity | UTF-16→byte conversion at the boundary only |
| PSD text out | `app/src/engine/psdexport.ts` — family name in `font.name`, `"\r"` between lines, run lengths in UTF-16 code units, `boxBounds` from wrap | identical descriptor bytes |
| Font loading | `app/src/main.ts:5973-5996` — `FontFace` from file bytes, family = filename, no weight/style descriptor → browser synthesises bold/italic | private face registration + explicit synthesis decision |
| Family matching | `app/src/main.ts:1081-1092` — lowercase, strip non-alphanumerics, exact then prefix; `psd.ts` strips `-Bold/Italic/...` suffixes | same normalisation, plus PostScript name |

## 1. Shaping and layout

Three viable stacks; all are pure Rust (no DirectWrite/CoreText/fontconfig), which is why they are the candidates at all.

**cosmic-text 0.19** is the shortest path. It states that "Shaping utilizes harfrust, font discovery utilizes fontdb, and the rasterization is optional and utilizes swash", and it depends on `unicode-bidi`, `unicode-linebreak`, `unicode-script`, `unicode-segmentation` — i.e. shaping, bidi, break opportunities and script itemisation are already wired together ([crate docs](https://docs.rs/cosmic-text/0.19.0/cosmic_text/)). Note it shapes with **harfrust**, not rustybuzz (both HarfBuzz ports). Styled spans are a first-class API: `Buffer::set_rich_text` takes `(text, Attrs)` pairs, and `Attrs` carries `family`, `stretch`, `style`, `weight`, `color_opt`, per-span `metrics_opt`, `font_features`, `text_decoration` and `letter_spacing_opt` — documented as "Letter spacing (tracking) in EM" ([`Attrs`](https://docs.rs/cosmic-text/0.19.0/cosmic_text/struct.Attrs.html)). That covers every attribute Guazzo's `TextSeg` has (`app/src/engine/document.ts`), plus two it lacks (features, tracking). `Buffer` also exposes `set_wrap`, `set_tab_width` ("number of spaces between tab stops"), `set_hinting`, `hit(x,y)`, `cursor_position`, `cursor_motion`, and `layout_runs()` ([`Buffer`](https://docs.rs/cosmic-text/0.19.0/cosmic_text/struct.Buffer.html)). Cluster indices are byte ranges into the buffer's text, so mapping back to PSD's UTF-16 run offsets is a single conversion layer.

**parley 0.13** gives a cleaner style model but a thinner editor. `Layout` performs "shaping, line-breaking, bidi-reordering, alignment" and can be re-broken for a new wrap width without rebuilding ([parley](https://docs.rs/parley/0.13.0/parley/)). Style is a property stream: `RangedBuilder::push(StyleProperty::…, range)` over a 27-variant `StyleProperty` that includes `FontFamily`, `FontSize`, `FontWidth`, `FontStyle`, `FontWeight`, `FontFeatures`, `Locale`, `LetterSpacing`, `WordSpacing`, `LineHeight`, `VerticalAlign`, `WordBreak`, `OverflowWrap`, `WhiteSpaceCollapse` ([`StyleProperty`](https://docs.rs/parley/0.13.0/parley/style/enum.StyleProperty.html)). Letter/word spacing are separate properties, which is closer to CSS than cosmic-text's EM-only tracking. The catch: parley's editor layer is `PlainEditor`, documented as "Basic plain text editor with a single style applied to the entire text" ([`editing`](https://docs.rs/parley/0.13.0/parley/editing/index.html)) — rich editing is entirely ours either way. Line breaking quality depends on the `complex-scripts` feature; without it "a lightweight segmenter … falls back to character-level breaks" ([parley features](https://docs.rs/parley/0.13.0/parley/)).

**rustybuzz + swash directly** is the maximum-control option and the most work. rustybuzz is "A complete harfbuzz shaping algorithm port to Rust" exposing `shape(&Face, &UnicodeBuffer, &[Feature]) -> GlyphBuffer` plus `ShapePlan` ([rustybuzz](https://docs.rs/rustybuzz/0.20.1/rustybuzz/)). It does shaping only: one face, no bidi, no UAX #14 breaks, no fallback, no raster. You would add `unicode-bidi` for reordering ([UAX #9](https://www.unicode.org/reports/tr9/)), `unicode-linebreak` for break opportunities ([UAX #14](https://www.unicode.org/reports/tr14/)), `unicode-segmentation` for clusters ([UAX #29](https://www.unicode.org/reports/tr29/)), plus fontdb and swash. Break opportunities are explicitly not the decision: UAX #14 "produces a set of positions called 'break opportunities'", leaving line selection to the layout system ([UAX #14 §1](https://www.unicode.org/reports/tr14/)).

Kerning and ligatures are not a separate feature knob: they are GSUB/GPOS lookups applied by the shaper (`harfrust`/rustybuzz), and are disabled only by disabling features (`Attrs::font_features`, `StyleProperty::FontFeatures`). The current app never disables them — canvas `fillText` applies the font's default features — so the port should keep defaults and only expose features later if a PSD file demands it.

Fallback is the main reason to take cosmic-text or parley rather than a hand stack. fontdb explicitly does **not** implement fallback: "A font fallback mechanism. This library can be used to implement a font fallback mechanism, but it doesn't implement one" ([fontdb](https://docs.rs/fontdb/0.24.0/fontdb/)). cosmic-text's `FontSystem` supplies it (`get_font_matches`, optional `Fallback` impl), parley's `FontContext` wraps `fontique` for the same job ([parley](https://docs.rs/parley/0.13.0/parley/)).

Emoji: colour glyphs need a colour source, not a coverage mask. swash's scaler offers `scale_color_outline` for layered COLR fonts (e.g. Segoe UI Emoji) and `scale_color_bitmap` for CBDT/sbix strikes, and `Render` accepts an ordered source list such as `[ColorOutline(0), ColorBitmap(BestFit), Outline]` ([`swash::scale`](https://docs.rs/swash/0.2.10/swash/scale/index.html)). Plan for two output kinds: 8-bit coverage (text) and RGBA/COLR layers (emoji), composited the same way.

**Verdict:** cosmic-text for shaping/layout; keep parley as the fallback if CJK/Thai breaking or CSS-faithful `letter-spacing`/`word-spacing`/`line-height` end up mattering more than integration cost.

## 2. Font discovery and loading

fontdb is the discovery layer in both candidate stacks. Its `Database::load_system_fonts` "Attempts to load system fonts. Supports Windows, Linux and macOS … this method will simply scan some predefined directories. Which means that fonts that are not in those directories must be added manually", and the crate states plainly: "The library does not interact with the system API" ([`Database`](https://docs.rs/fontdb/0.24.0/fontdb/struct.Database.html), [crate docs](https://docs.rs/fontdb/0.24.0/fontdb/)). Consequences for a desktop app on three platforms:

- Windows: fonts under `%WINDIR%\Fonts` are found; per-user installs outside scanned directories are not. If the app must see them, enumerate `HKCU\Software\Microsoft\Windows NT\CurrentVersion\Fonts` and feed bytes via `load_font_data` — fontdb will not do it.
- macOS: system and `/Library/Fonts` style directories are scanned; document-scoped or app-bundled fonts have to be registered manually.
- Linux: fontconfig-style directories are scanned, but fontconfig configuration/aliases are not consulted, so generic-family resolution is whatever `set_sans_serif_family` etc. were set to — `Database::new()` wires generic families to Times New Roman / Arial / Comic Sans MS / Impact / Courier New ([`Database`](https://docs.rs/fontdb/0.24.0/fontdb/struct.Database.html)).

Private faces (user-dropped `.ttf/.otf/.woff/.woff2`, `app/src/main.ts:5973-5996`) go in as separate sources: `load_font_data(Vec<u8>)` or `load_font_source(Source::Binary(..))`, each returning a `TinyVec<[ID; 8]>` because one file can hold several faces ([`Database`](https://docs.rs/fontdb/0.24.0/fontdb/struct.Database.html)). Keep them in a second `Database` (or tag IDs) so a user font cannot silently shadow a system family — the current app adds to `document.fonts`, which *does* shadow by family name, so the browser behaviour is "last added wins".

Names: `FaceInfo` carries the family list, `post_script_name`, weight, style, stretch, monospaced flag and face index, and `Database::query(&Query)` is "a CSS-like query" returning the best face id ([`Database`](https://docs.rs/fontdb/0.24.0/fontdb/struct.Database.html)). PSD stores a family name in `font.name` (`app/src/engine/psdexport.ts`) but real Photoshop files frequently carry PostScript names such as `Arial-BoldMT`. So resolve in this order, each with the app's normalisation (lowercase, strip non-alphanumerics, `app/src/main.ts:1081-1092`): exact family → exact PostScript name → family with style suffix stripped (`app/src/engine/psd.ts` strips `-Bold/Italic/BoldItalic/Regular/...` and `MT/PS`) → prefix match → family fallback + warning. Store both the requested name (for PSD write-back) and the resolved `fontdb::ID` (for shaping).

Style matching is `Query { families, weight, style, stretch }`; weight is 1–1000 in both fontdb and swash. If only a Regular face exists, the browser currently **synthesises** bold/italic (`app/src/main.ts:5973-5996` registers no descriptors), and CSS font synthesis is specified, not accidental ([CSS Fonts 4](https://www.w3.org/TR/css-fonts-4/)). swash models the same decision: `Synthesis` reports "synthesis suggestions" for a face that does not match the requested attributes ([swash](https://docs.rs/swash/0.2.10/swash/)). Decide once, store a flag per run, and apply the same embolden/oblique transform in the raster stage so the mask matches the on-screen preview.

Missing fonts must not be silent: record `(requested_family, resolved_family, synthetic_flags)` in the layer, show a substitution badge, and keep writing the original family on PSD export so an uninstalled font survives a round-trip. That is what the app does today (it writes `seg.font` unchanged, `app/src/engine/psdexport.ts`).

## 3. Rasterization

Use **swash**, not ab_glyph, for layer output. ab_glyph is an outline-to-coverage rasteriser: `outline_glyph` returns an `OutlinedGlyph` whose `draw` closure yields per-pixel coverage ([ab_glyph](https://docs.rs/ab_glyph/0.2.32/ab_glyph/)). It does no hinting, no subpixel positioning, no colour fonts, and its `glyph_id(char)` is a cmap lookup with no shaping — fine for a bitmap-font cache, wrong for this pipeline. swash's `scale` module is explicitly "Scaling, hinting and rasterization of visual glyph representations", with a per-thread `ScaleContext` (LRU caches), a `Scaler` built as `context.builder(font).size(px).hint(bool).build()`, and `Render` combining source selection, format, subpixel offset and effects ([`swash::scale`](https://docs.rs/swash/0.2.10/swash/scale/index.html)).

Rendering a layer, concretely:

1. Shape once per layer at document scale with cosmic-text, keeping `LayoutRun`/glyph byte ranges.
2. For each glyph: `Render::new(&[Source::ColorOutline(0), Source::ColorBitmap(StrikeWith::BestFit), Source::Outline]).format(Format::Alpha).offset(Vector::new(x.fract(), y.fract())).render(&mut scaler, gid)`. The fractional `.offset` **is** the subpixel positioning; pass the pen position's fraction, not a rounded position, or advances will visibly differ from canvas.
3. Blend the returned `Image` (`placement.left/top`, `data`, `content`) into an 8-bit coverage buffer at `origin + placement`, then colourise `rgb` × coverage into premultiplied RGBA at composite time. Keep the mask R8 so re-colouring and layer effects do not re-rasterise.
4. Cache key: `(face_id, gid, px_bits, subpixel_bucket, hint, variations)` → mask; quantise px to 1/64 and subpixel to 1/4 px, or the atlas explodes on unquantised keys.

Hinting: swash takes a boolean on the scaler, cosmic-text exposes `Buffer::set_hinting` ([`Buffer`](https://docs.rs/cosmic-text/0.19.0/cosmic_text/struct.Buffer.html)). For document layers render **unhinted** with subpixel offsets: a Photoshop layer must be resolution-independent and re-rasterised when zoom changes, and hinted advances snap to the pixel grid you are not committing to. Hint only the on-screen editor overlay at 100% if it looks better. Note the documented `scale` surface has no gamma or contrast parameter, so swash output is linear coverage; the browser's gamma/contrast ("text contrast", "gamma correction") is platform- and flag-dependent and is one of the places a match is impossible in principle.

Matching browser `fillText` honestly:

- **Matches:** advance widths and therefore wrap points (same font, same size, unhinted/subpixel advances are what DirectWrite/CoreText produce before grid-fitting), baseline placement, per-run colour, underline/strike geometry once you copy the app's `0.2*size` gap and `round(size/14)` thickness (`app/src/main.ts:1980-2049`), and ink bounding boxes if you compute them from the same outlines.
- **Cannot match exactly:** hinting and stem darkening, subpixel RGB fringing, the browser's synthetic bold (stroke/embolden amount is not specified — CSS only says synthesis "may" occur, [CSS Fonts 4](https://www.w3.org/TR/css-fonts-4/)), synthetic oblique angle, font fallback choice, emoji rendering (COLR vs CBDT vs bitmap strikes differ per platform), and gamma. The canvas spec defines `fillText`/`measureText` and `TextMetrics` fields but does not pin a rasterisation algorithm ([WHATWG canvas](https://html.spec.whatwg.org/multipage/canvas.html)).
- Practical target: match **metrics and layout**, not pixels. Golden tests should compare wrap points, line count, ink bbox (±0.5 px) and mask dimensions, not per-pixel diffs.

One subtlety that will bite: the app's line ascent/descent come from `actualBoundingBoxAscent/Descent`, which are the **ink** box of the drawn string, not the font's ascent/descent. Per the spec these are distances from the alignment point to the bounding rectangle of the text ([WHATWG canvas](https://html.spec.whatwg.org/multipage/canvas.html)). So a line of "AAA" and a line of "aaa" can have different heights, and the app falls back to `0.9em`/`0.3em` when the ink box is empty (`app/src/main.ts:1931-1977`). To reproduce, compute per-run ink bbox from scaled outlines (or from swash `Image.placement` union) and apply the same `max(ink, 0.9em)` / `max(ink, 0.3em)` rule; using font metrics instead will shift every line.

## 4. Editing

Do not try to grow `egui::TextEdit` into a rich editor. Its own docs describe "A text region that the user can edit the contents of"; per-widget styling is one `FontId` + one `TextColor`, and the only hook is `.layouter(...)`, documented as "Override how text is being shown inside the TextEdit … can be used to implement things like syntax highlighting", called at least once per frame ([`TextEdit`](https://docs.rs/egui/0.37.0/egui/widgets/text_edit/struct.TextEdit.html)). A whole-buffer `LayoutJob` galley gives per-range paint colours, but editing state remains a single cursor/selection over the underlying `String`, with no per-range attribute model to insert into. That is a display hack, not a document model.

Architecture instead: `TextEditor` owns the rich document and a custom-painted widget; egui/winit only deliver events and host the IME. Keep the model as `Vec<StyledLine>` where each line is `Vec<Run { text: String, style: StyleId }>`; store caret/selection as byte offsets snapped to grapheme boundaries, plus a `StyleId` table. Layout comes from `TextEngine`, so caret hit-testing is `Buffer::hit(x, y)` and caret geometry is `Buffer::cursor_position` ("y is the top of the line") ([`Buffer`](https://docs.rs/cosmic-text/0.19.0/cosmic_text/struct.Buffer.html)); selection rectangles come from the same layout run, painted by us.

IME is the hard part and it is **not** in cosmic-text or parley: cosmic-text's `Editor` has `insert_at`, `delete_range`, `copy_selection`, `apply_change`, `cursor_motion`, but no preedit/composition API ([`Editor`](https://docs.rs/cosmic-text/0.19.0/cosmic_text/struct.Editor.html)). The platform contracts:

- **Windows** (TSF): "Microsoft Windows Text Services Framework (TSF) is a system service … A TSF text service provides multilingual support and delivers text services such as keyboard processors, handwriting recognition, and speech recognition", "designed for use by Component Object Model (COM) programmers" ([TSF](https://learn.microsoft.com/en-us/windows/win32/tsf/text-services-framework)). Full TSF means implementing `ITextStoreACP`/`ITfContextOwnerCompositionSink`; that is weeks of COM. The pragmatic route is winit's IME events, which is what every Rust GUI does.
- **winit** abstracts it as `Ime::Enabled`, `Ime::Preedit(String, Option<(usize, usize)>)`, `Ime::Commit(String)`, `Ime::Disabled`; the preedit cursor is "byte-wise indexed", and winit sends an empty `Preedit` right before `Commit`; the candidate box is placed with `Window::set_ime_cursor_area` ([winit `Ime`](https://docs.rs/winit/0.30.13/winit/event/enum.Ime.html)). Implement `set_ime_cursor_area` on every caret move or the candidate window drifts.
- **Linux**: Wayland `zwp_text_input_v3` sends `preedit_string(text, cursor_begin, cursor_end)` and `commit_string(text)`; "indices and lengths are in bytes", state is double-buffered and applied on `done(serial)`, and `delete_surrounding_text` must be honoured for some engines ([text-input-v3](https://wayland.app/protocols/text-input-unstable-v3)). On X11 winit exposes XIM, which ibus/fcitx also serve.
- **macOS**: `NSTextInputClient` — `setMarkedText:selectedRange:replacementRange:` for composition, `insertText:replacementRange:` for commit, `firstRectForCharacterRange:actualRange:` for the candidate window ([NSTextInputClient](https://developer.apple.com/documentation/appkit/nstextinputclient)).

Preedit must render inline at the caret with underline/segment styling (Wayland even ships `preedit_hint` styles), must never enter the undo stack as text, and must be discarded on blur. Backspace during composition must delete inside the preedit, not the document.

Undo/redo: model every mutation as a command (`Insert { at, text, style }`, `Delete { range }`, `Restyle { range, style }`, `Move` is not undoable) and coalesce consecutive inserts within ~500 ms or within one IME session. cosmic-text exposes `start_change`/`finish_change`/`apply_change` and keeps `cosmic_undo_2` as an optional dependency ([`Editor`](https://docs.rs/cosmic-text/0.19.0/cosmic_text/struct.Editor.html)) — usable, but a plain command stack is easier to make deterministic and to test. Do not repeat today's behaviour (the contenteditable relies on the browser's native undo stack, `app/src/main.ts:1579-1614`); that stack does not survive the port.

Clipboard: use `arboard` (text, HTML and images through one API) rather than winit, which has no clipboard ([arboard](https://docs.rs/arboard/latest/arboard/)). Copy should emit `text/plain` plus the app's own JSON run format so a paste inside Guazzo keeps per-run styles; paste from external apps yields plain text with the caret's style.

Key handling to preserve: Enter commits, Shift+Enter inserts a newline, Escape cancels and reverts (`app/src/main.ts:1579-1614`). In a custom widget, route these before the IME sees them only when no composition is active.

## 5. Metrics, baselines and stable line breaks

Font metrics per face: swash `Metrics` gives `units_per_em`, `ascent` ("Distance from the baseline to the top of the alignment box"), `descent`, `leading` ("Recommended additional spacing between lines"), `cap_height`, `x_height`, `underline_offset`, `strikeout_offset`, `stroke_size`, plus `vertical_*`, and `scale(ppem)`/`linear_scale(s)` to get pixels ([swash `Metrics`](https://docs.rs/swash/0.2.10/swash/struct.Metrics.html)). These are per-face and unrounded; do not "fix" them to integers at load time.

Line box: cosmic-text does not derive line height from the font — `Buffer::new` takes `Metrics`, and `Metrics::new(font_size, line_height)` sets the line box explicitly ([`Buffer`](https://docs.rs/cosmic-text/0.19.0/cosmic_text/struct.Buffer.html)). That is good news, because the app's line box is *not* font-metric based: `ascent = max(ink_ascent, 0.9*size)`, `descent = max(ink_descent, 0.3*size)`, plus `gap = max(1, round(0.2*base_size))` (`app/src/main.ts:1931-2049`). Set `line_height = ascent+descent+gap` per line if you want the same look, or accept cosmic-text's uniform line height and lose vertical parity. Recommend: compute per-line boxes ourselves from ink bboxes and feed those through, keeping the `Buffer` purely for shaping and cluster mapping.

Baseline: the app draws at `y + ascent` with `textBaseline="alphabetic"`, starting at `y = 1` inside a mask of height `ceil(Σ(ascent+descent)+gap)+2` (`app/src/main.ts:1980-2049`). Reproduce as integers; rounding order matters (`ceil` of the sum, not sum of ceils) if masks must match size.

PSD semantics: a text layer's `TySh` record holds a 6-value transform matrix, a text descriptor, a warp version plus warp descriptor, and left/top/right/bottom doubles ([Adobe PSD spec](https://www.adobe.com/devnet-apps/photoshop/fileformatashtml/)). The descriptor's engine blob is not publicly specified; readers such as ag-psd treat it opaquely ([ag-psd](https://github.com/Agamnentzar/ag-psd)). Guazzo currently requires the matrix to be identity within `1e-4` and otherwise keeps pixels (`app/src/engine/psd.ts`), so the port should store the transform in the recipe (to *preserve* it on re-export) while continuing to bake rotated/mirrored text.

Layer bounds stability rules: (1) wrap width is an integer document-space value; (2) re-export writes `boxBounds` from the wrap, not from ink, or the next import shrinks the box (the app already does this, `app/src/engine/psdexport.ts`); (3) bounds are `ceil` of the ink union plus the app's `+2` border, never recomputed from a zoomed layout; (4) layout cache key includes font IDs, size (quantised), wrap width and style-table generation, so a font becoming available invalidates every layer that fell back.

## 6. Semantic traps

| Trap | Reality | Mitigation |
| --- | --- | --- |
| UTF-16 vs UTF-8 | PSD runs are `length` in UTF-16 code units (`app/src/engine/psdexport.ts`); JS `str.length` is UTF-16; Rust `str` is UTF-8; winit preedit cursors and Wayland indices are byte offsets ([winit](https://docs.rs/winit/0.30.13/winit/event/enum.Ime.html), [text-input-v3](https://wayland.app/protocols/text-input-unstable-v3)) | one newtype per unit (`U16Len`, `ByteIdx`, `GraphemeIdx`), conversions at module boundaries only |
| Grapheme clusters | caret, selection, backspace and hard-wrap must move by extended grapheme clusters ([UAX #29](https://www.unicode.org/reports/tr29/)); the app hard-breaks by `Array.from` code points, which splits flags/ZWJ emoji (`app/src/main.ts:1931-1977`) | `unicode-segmentation` `graphemes(true)`; never index a lone surrogate half |
| Combining marks | UAX #14 treats a combining sequence as its base and forbids a break before the mark ([UAX #14 LB9](https://www.unicode.org/reports/tr14/)) | rely on the library's cluster boundaries; do not split clusters when styling |
| RTL | bidi reordering happens per line after breaking ([UAX #9](https://www.unicode.org/reports/tr9/)); caret x depends on visual order | use `Buffer::hit`/`cursor_position`/`is_rtl`, never `x += advance` heuristics |
| Tabs | cosmic-text expands tabs to `tab_width` spaces; the browser's contenteditable inserts a literal `\t` and CSS `tab-size` decides | define one `tab_width` in em and apply it in measure *and* raster |
| Newlines | the importer breaks on `\r`, `\r\n` and `\n`, the exporter writes `"\r"` between lines (`app/src/engine/psd.ts`, `psdexport.ts`) | store `\n` internally, convert only at PSD I/O |
| Fallback differences | browser fallback (DirectWrite/CoreText/fontconfig) vs fontdb directory scan pick different faces for the same family gap | persist resolved face ids in the layer, re-resolve on font-set change, surface substitutions |
| Hinting at small sizes | hinted advances snap to the pixel grid; canvas may hint, swash is unhinted unless told otherwise | render layers unhinted + subpixel; hint only the editor overlay |
| DPI scaling | the app's overlay scales by `scale` (`app/src/main.ts:1617-1628`), the layer is document-space | keep two coordinate spaces, quantise only in the raster call; no DPI in PSD values |
| Subpixel vs grayscale AA | RGB subpixel masks fringe when composited over transparency | coverage (Alpha) masks for layers, subpixel only for opaque UI text |

## 7. Recommendation

Crates: `cosmic-text = "0.19"` (shaping/layout/bidi/fallback/clusters), `fontdb = "0.24"` (already re-exported by cosmic-text), `swash = "0.2"` (raster, colour glyphs), `unicode-segmentation` (caret + hard breaks), `arboard` (clipboard); optional `cosmic_undo_2` only if the command stack is not hand-rolled. Nothing C-linked, nothing that needs a system text API.

Architecture:

```
TextEngine                     // one per app, owns all font state
  font_system: FontSystem      // system DB + private face DB
  scale_cx: swash::ScaleContext
  layouts: Lru<(RecipeKey, f32 scale), Arc<ShapedLayer>>
  fn resolve(&mut self, requested: &str, bold, italic) -> ResolvedFace
  fn layout(&mut self, recipe: &TextRecipe) -> Arc<ShapedLayer>
  fn raster(&mut self, layer: &ShapedLayer, scale: f32) -> Mask   // R8 + optional COLR tiles

TextEditor                     // one per open text layer
  doc: Vec<StyledLine>         // runs reference StyleId
  caret: ByteIdx, anchor: ByteIdx, preedit: Option<Preedit>
  undo: CommandStack
  fn on_ime(&mut self, ev: ImeEvent, engine: &mut TextEngine)
  fn hit(&self, p: Point, engine: &TextEngine) -> ByteIdx
```

`TextRecipe` should be the Rust mirror of `TextLayerMeta` (`app/src/engine/document.ts`) with `lines: Vec<Vec<TextSeg>>`, `x/y/w/h/wrap/box_h/size/color/align`; `TextSeg` borrows or interns its family string. Keep `runFontSize`/`runColour` clamps (`app/src/engine/textruns.ts`) in one function shared by importer, editor and raster, so nothing can produce an out-of-range style.

Prototype order:

1. Font resolution + `resolve()` tests: take the PSD names seen in real files, assert family/PostScript/prefix matching and synthetic flags.
2. Metric parity harness: render ~20 fixtures in the current browser app, dump wrap points, line count, ink bbox; compare against cosmic-text + swash. This is the go/no-go gate.
3. Per-run spans + wrap + justify/centre/right, reproducing `gap = 0.2*size`, `+2` padding and draw order.
4. Layer raster + PSD round-trip: export, reopen in Photoshop, re-import, assert `boxBounds` and run lengths survive.
5. Editor: caret/selection/hit-testing, then IME on Windows (winit events), then undo and clipboard.

Five things that matter most:

- cosmic-text gives shaping, bidi, break opportunities, fallback and cluster→byte mapping in one object; a hand-built rustybuzz stack re-implements four specs.
- fontdb scans directories and does not call the system font API — user-installed and bundled fonts must be registered explicitly on all three platforms.
- Rasterise with swash, unhinted, at fractional pen offsets, into R8 coverage; keep colour glyphs on a separate COLR/bitmap path.
- Reproduce the app's *ink-box* ascent/descent (`max(0.9em)`/`max(0.3em)` fallbacks), not font `ascent/descent`, or every line shifts.
- egui's `TextEdit` cannot host per-run styles; write a custom editor widget and let egui/winit deliver events. IME composition must be modelled explicitly and never enter undo.

Three riskiest unknowns:

1. **Font identity parity.** Whether fontdb + swash resolve the same face the browser did for a given PSD family string, especially for synthetic bold/italic and for fonts installed outside scanned directories. If not, every wrap point moves. Needs the fixture corpus from step 2 before committing.
2. **`actualBoundingBox*` emulation.** Canvas reports ink extents of the shaped string; swash gives per-glyph bitmaps and outlines. Whether the union of scaled outlines reproduces the browser's ascent/descent closely enough (and cheaply enough per keystroke) is unproven.
3. **IME behaviour on Windows.** winit's byte-indexed `Preedit`/`Commit` is a thin layer over TSF; whether candidate placement, `delete_surrounding_text`, and CJK commit/backspace behave acceptably without a real `ITextStoreACP` implementation is the largest schedule risk, and it is only testable on Windows with real IMEs.
