//! Basic text rasterizer for the native shell.
//!
//! Guazzo's text layers keep a recipe alongside their pixels so the layer can
//! be edited again. This module only rasterizes the committed pixels; the
//! recipe shape lives in `main.rs`.

use cosmic_text::{
    Align, Attrs, Buffer, Color, Family, FontSystem, Metrics, Shaping, Style, SwashCache, Weight,
};
use std::cell::RefCell;
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, OnceLock};

static FONT_FAMILIES: OnceLock<Vec<String>> = OnceLock::new();
static LOADED_FONTS: OnceLock<Mutex<Vec<LoadedFont>>> = OnceLock::new();

#[derive(Clone)]
struct LoadedFont {
    family: String,
    data: Arc<Vec<u8>>,
}

fn loaded_fonts() -> &'static Mutex<Vec<LoadedFont>> {
    LOADED_FONTS.get_or_init(|| Mutex::new(Vec::new()))
}

/// Shared shaping engine for the Text tool. Building a FontSystem scans the
/// platform font database, so it and the swash cache are created once per
/// thread and reused by every rasterize and measure call.
struct TextEngine {
    font_system: FontSystem,
    cache: SwashCache,
    /// User font data already installed in the font system, tracked so a font
    /// imported before the engine was first used is not installed twice.
    installed: Vec<Arc<Vec<u8>>>,
}

impl TextEngine {
    fn new() -> Self {
        let mut font_system = FontSystem::new();
        let mut installed = Vec::new();
        if let Ok(fonts) = loaded_fonts().lock() {
            for font in fonts.iter() {
                font_system.db_mut().load_font_data((*font.data).clone());
                installed.push(font.data.clone());
            }
        }
        Self {
            font_system,
            cache: SwashCache::new(),
            installed,
        }
    }
}

thread_local! {
    static TEXT_ENGINE: RefCell<TextEngine> = RefCell::new(TextEngine::new());
}

/// Installed plus user-loaded font families, sorted and deduplicated.
/// Platform fonts are enumerated once per process because `FontSystem::new`
/// scans the platform font database.
pub fn font_families() -> Vec<String> {
    let system = FONT_FAMILIES.get_or_init(|| {
        let mut font_system = FontSystem::new();
        let mut names = BTreeSet::new();
        for face in font_system.db_mut().faces() {
            for (family, _) in &face.families {
                let family = family.trim();
                if !family.is_empty() {
                    names.insert(family.to_owned());
                }
            }
        }
        names.into_iter().collect()
    });

    let mut names: BTreeSet<String> = system.iter().cloned().collect();
    if let Ok(fonts) = loaded_fonts().lock() {
        names.extend(fonts.iter().map(|font| font.family.clone()));
    }
    names.into_iter().collect()
}

/// Register a `.ttf`/`.otf` file for the Text tool. Returns the family name
/// reported by the font itself, so rasterization can select it by name.
pub fn load_font(data: Vec<u8>) -> Result<String, String> {
    if data.is_empty() {
        return Err("font file is empty".to_owned());
    }
    if data.len() > 64 * 1024 * 1024 {
        return Err("font file is larger than 64 MB".to_owned());
    }

    let data = if data.starts_with(b"wOFF") {
        let decoded =
            wuff::decompress_woff1(&data).map_err(|_| "font file is not a readable WOFF font")?;
        if decoded.len() > 64 * 1024 * 1024 {
            return Err("font file is larger than 64 MB".to_owned());
        }
        decoded
    } else if data.starts_with(b"wOF2") {
        let decoded =
            wuff::decompress_woff2(&data).map_err(|_| "font file is not a readable WOFF2 font")?;
        if decoded.len() > 64 * 1024 * 1024 {
            return Err("font file is larger than 64 MB".to_owned());
        }
        decoded
    } else {
        data
    };

    let mut font_system = FontSystem::new();
    let ids = font_system
        .db_mut()
        .load_font_source(fontdb::Source::Binary(Arc::new(data.clone())));
    let face = ids
        .first()
        .and_then(|id| font_system.db().face(*id))
        .ok_or_else(|| "font file is not a readable TTF/OTF font".to_owned())?;
    let family = face
        .families
        .iter()
        .map(|(name, _)| name.trim())
        .find(|name| !name.is_empty())
        .ok_or_else(|| "font file has no family name".to_owned())?
        .to_owned();

    let shared = Arc::new(data);
    {
        let mut fonts = loaded_fonts()
            .lock()
            .map_err(|_| "font registry is unavailable".to_owned())?;
        if let Some(existing) = fonts.iter_mut().find(|font| font.family == family) {
            existing.data = shared.clone();
        } else {
            fonts.push(LoadedFont {
                family: family.clone(),
                data: shared.clone(),
            });
        }
    }
    // Install the family into the shared engine as well so freshly imported
    // faces are immediately usable for shaping and rasterization.
    TEXT_ENGINE.with(|engine| {
        let mut engine = engine.borrow_mut();
        if !engine
            .installed
            .iter()
            .any(|installed| Arc::ptr_eq(installed, &shared))
        {
            engine
                .font_system
                .db_mut()
                .load_font_data((*shared).clone());
            engine.installed.push(shared.clone());
        }
    });
    Ok(family)
}

pub struct RasterText {
    pub rgba: Vec<u8>,
    pub width: usize,
    pub height: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

impl TextAlign {
    fn cosmic(self) -> Align {
        match self {
            Self::Left => Align::Left,
            Self::Center => Align::Center,
            Self::Right => Align::Right,
        }
    }
}

/// Lay out and rasterize `text`, returning straight-alpha RGBA pixels.
///
/// `wrap` is the box width in document pixels; `None` means auto width.
/// Returns `None` for empty text or a rasterizer failure.
#[allow(clippy::too_many_arguments)] // mirrors the text recipe's style fields
/// One styled run inside a text layer. `text` may contain no newlines; the
/// caller supplies line breaks via the outer line list.
#[derive(Clone, Debug)]
pub struct RunStyle {
    pub text: String,
    pub size: f32,
    pub color: [u8; 3],
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    pub font: String,
}

/// Rasterize per-run styled text. This is the rich counterpart of
/// [`rasterize_text`] and keeps font, size, colour and decorations per run.
pub fn rasterize_runs(
    lines: &[Vec<RunStyle>],
    align: TextAlign,
    wrap: Option<f32>,
) -> Option<RasterText> {
    TEXT_ENGINE.with(|engine| {
        let mut engine = engine.borrow_mut();
        rasterize_runs_inner(&mut engine, lines, align, wrap)
    })
}

fn rasterize_runs_inner(
    engine: &mut TextEngine,
    lines: &[Vec<RunStyle>],
    align: TextAlign,
    wrap: Option<f32>,
) -> Option<RasterText> {
    let mut text = String::new();
    let mut spans: Vec<(usize, usize, Attrs<'_>)> = Vec::new();
    let mut max_size = 1.0f32;
    for (line_index, line) in lines.iter().enumerate() {
        if line_index > 0 {
            text.push('\n');
        }
        for run in line {
            if run.text.is_empty() {
                continue;
            }
            let size = run.size.clamp(1.0, 1000.0);
            max_size = max_size.max(size);
            let start = text.len();
            text.push_str(&run.text);
            let family = if run.font.trim().is_empty() {
                "Arial"
            } else {
                run.font.trim()
            };
            let ink = Color::rgb(run.color[0], run.color[1], run.color[2]);
            let mut attrs = Attrs::new()
                .family(Family::Name(family))
                .metrics(Metrics::new(size, (size * 1.25).max(size + 1.0)))
                .color(ink);
            if run.bold {
                attrs = attrs.weight(Weight::BOLD);
            }
            if run.italic {
                attrs = attrs.style(Style::Italic);
            }
            if run.underline {
                attrs = attrs.underline(cosmic_text::UnderlineStyle::Single);
            }
            if run.strike {
                attrs = attrs.strikethrough();
            }
            spans.push((start, text.len(), attrs));
        }
    }
    if text.trim().is_empty() {
        return None;
    }
    let line_height = (max_size * 1.25).max(max_size + 1.0);
    let width_limit = wrap.filter(|w| w.is_finite() && *w > 0.0).unwrap_or(4096.0);

    let font_system = &mut engine.font_system;
    let cache = &mut engine.cache;
    let metrics = Metrics::new(max_size, line_height);
    let mut buffer = Buffer::new(font_system, metrics);
    let mut buffer = buffer.borrow_with(font_system);

    let default = Attrs::new()
        .family(Family::Name("Arial"))
        .metrics(Metrics::new(max_size, line_height))
        .color(Color::rgb(255, 255, 255));
    buffer.set_size(Some(width_limit.max(max_size)), None);

    // set_rich_text only receives the span slices, so any character between
    // spans is dropped. The line separators sit between spans, so they must be
    // emitted as their own spans or every explicit line break is lost and the
    // committed text joins into one wrapped paragraph.
    let mut rich: Vec<(&str, Attrs<'_>)> = Vec::with_capacity(spans.len() + 4);
    let mut cursor = 0usize;
    for (start, end, attrs) in &spans {
        if *start > cursor {
            rich.push((&text[cursor..*start], default.clone()));
        }
        rich.push((&text[*start..*end], attrs.clone()));
        cursor = *end;
    }
    if cursor < text.len() {
        rich.push((&text[cursor..], default.clone()));
    }
    buffer.set_rich_text(rich, &default, Shaping::Advanced, Some(align.cosmic()));

    let mut content_w: f32 = 0.0;
    let mut content_h: f32 = 0.0;
    for run in buffer.layout_runs() {
        content_w = content_w.max(run.line_w);
        content_h = content_h.max(run.line_top + line_height);
    }
    if content_w <= 0.0 || content_h <= 0.0 {
        return None;
    }
    let width = (content_w.ceil() as usize).saturating_add(4).max(1);
    let height = (content_h.ceil() as usize).saturating_add(4).max(1);
    let mut rgba = vec![0u8; width * height * 4];

    buffer.draw(cache, Color::rgb(255, 255, 255), |x, y, w, h, color| {
        let alpha = color.a();
        if alpha == 0 {
            return;
        }
        let gx = x + 2;
        let gy = y + 2;
        if gx < 0 || gy < 0 || gx as usize >= width || gy as usize >= height {
            return;
        }
        let x0 = gx as usize;
        let y0 = gy as usize;
        let x1 = (x0 + w as usize).min(width);
        let y1 = (y0 + h as usize).min(height);
        for py in y0..y1 {
            for px in x0..x1 {
                let o = (py * width + px) * 4;
                let a = alpha as u32;
                let ia = 255 - a;
                rgba[o] = ((color.r() as u32 * a + rgba[o] as u32 * ia) / 255) as u8;
                rgba[o + 1] = ((color.g() as u32 * a + rgba[o + 1] as u32 * ia) / 255) as u8;
                rgba[o + 2] = ((color.b() as u32 * a + rgba[o + 2] as u32 * ia) / 255) as u8;
                rgba[o + 3] = ((a * 255 + rgba[o + 3] as u32 * ia) / 255) as u8;
            }
        }
    });

    Some(RasterText {
        rgba,
        width,
        height,
    })
}

#[allow(clippy::too_many_arguments)] // mirrors the text recipe's style fields
pub fn rasterize_text(
    text: &str,
    size: f32,
    color: [u8; 3],
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    align: TextAlign,
    font: &str,
    wrap: Option<f32>,
) -> Option<RasterText> {
    TEXT_ENGINE.with(|engine| {
        let mut engine = engine.borrow_mut();
        rasterize_text_inner(
            &mut engine,
            text,
            size,
            color,
            bold,
            italic,
            underline,
            strike,
            align,
            font,
            wrap,
        )
    })
}

#[allow(clippy::too_many_arguments)] // mirrors the text recipe's style fields
fn rasterize_text_inner(
    engine: &mut TextEngine,
    text: &str,
    size: f32,
    color: [u8; 3],
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    align: TextAlign,
    font: &str,
    wrap: Option<f32>,
) -> Option<RasterText> {
    if text.trim().is_empty() || !size.is_finite() || size <= 0.0 {
        return None;
    }
    let size = size.clamp(1.0, 1000.0);
    let line_height = (size * 1.25).max(size + 1.0);
    let width_limit = wrap.filter(|w| w.is_finite() && *w > 0.0).unwrap_or(4096.0);

    let font_system = &mut engine.font_system;
    let cache = &mut engine.cache;
    let metrics = Metrics::new(size, line_height);
    let mut buffer = Buffer::new(font_system, metrics);
    let mut buffer = buffer.borrow_with(font_system);

    let family = if font.trim().is_empty() {
        "Arial"
    } else {
        font.trim()
    };
    let mut attrs = Attrs::new().family(Family::Name(family));
    if bold {
        attrs = attrs.weight(Weight::BOLD);
    }
    if italic {
        attrs = attrs.style(Style::Italic);
    }
    let ink = Color::rgb(color[0], color[1], color[2]);
    attrs = attrs.color(ink);
    buffer.set_size(Some(width_limit.max(size)), None);
    buffer.set_text(text, &attrs, Shaping::Advanced, Some(align.cosmic()));

    // First pass: measure the content so the texture is exactly the size of
    // the visible glyphs rather than the whole wrap box.
    let mut content_w: f32 = 0.0;
    let mut content_h: f32 = 0.0;
    for run in buffer.layout_runs() {
        content_w = content_w.max(run.line_w);
        content_h = content_h.max(run.line_top + line_height);
    }
    if content_w <= 0.0 || content_h <= 0.0 {
        return None;
    }
    let width = (content_w.ceil() as usize).saturating_add(4).max(1);
    let height = (content_h.ceil() as usize).saturating_add(4).max(1);
    let mut rgba = vec![0u8; width * height * 4];

    buffer.draw(cache, ink, |x, y, w, h, color| {
        let alpha = color.a();
        if alpha == 0 {
            return;
        }
        let gx = x + 2;
        let gy = y + 2;
        if gx < 0 || gy < 0 || gx as usize >= width || gy as usize >= height {
            return;
        }
        let x0 = gx as usize;
        let y0 = gy as usize;
        let x1 = (x0 + w as usize).min(width);
        let y1 = (y0 + h as usize).min(height);
        for py in y0..y1 {
            for px in x0..x1 {
                let o = (py * width + px) * 4;
                let a = alpha as u32;
                let ia = 255 - a;
                rgba[o] = ((color.r() as u32 * a + rgba[o] as u32 * ia) / 255) as u8;
                rgba[o + 1] = ((color.g() as u32 * a + rgba[o + 1] as u32 * ia) / 255) as u8;
                rgba[o + 2] = ((color.b() as u32 * a + rgba[o + 2] as u32 * ia) / 255) as u8;
                rgba[o + 3] = ((a * 255 + rgba[o + 3] as u32 * ia) / 255) as u8;
            }
        }
    });

    if underline || strike {
        let thickness = (size / 18.0).round().clamp(1.0, 3.0) as i32;
        let runs: Vec<(f32, f32, f32)> = buffer
            .layout_runs()
            .filter_map(|run| {
                let (mut min_x, mut max_x) = (f32::INFINITY, f32::NEG_INFINITY);
                for glyph in run.glyphs {
                    min_x = min_x.min(glyph.x);
                    max_x = max_x.max(glyph.x + glyph.w);
                }
                (min_x.is_finite() && max_x > min_x).then_some((min_x, max_x, run.line_y))
            })
            .collect();
        for (min_x, max_x, baseline) in runs {
            for pass in 0..thickness {
                let y = if underline {
                    baseline + 2.0 + pass as f32
                } else {
                    baseline - size * 0.30 + pass as f32
                } as i32
                    + 2;
                if y < 0 || y as usize >= height {
                    continue;
                }
                let x0 = (min_x.floor() as i32 + 2).clamp(0, width as i32);
                let x1 = (max_x.ceil() as i32 + 2).clamp(0, width as i32);
                for x in x0..x1 {
                    let o = (y as usize * width + x as usize) * 4;
                    rgba[o] = ink.r();
                    rgba[o + 1] = ink.g();
                    rgba[o + 2] = ink.b();
                    rgba[o + 3] = 255;
                }
            }
        }
    }

    Some(RasterText {
        rgba,
        width,
        height,
    })
}

/// Measure the laid-out size of styled text without allocating or drawing a raster.
///
/// Returns (content_width, content_height) in document pixels, using the same
/// single layout pass as rasterize_text. Returns None for empty text or an
/// invalid size. The underline and strike flags are accepted for parity with
/// the rasterizer but do not affect layout.
#[allow(clippy::too_many_arguments)] // mirrors the text recipe's style fields
pub fn measure_text(
    text: &str,
    size: f32,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    align: TextAlign,
    font: &str,
    wrap: Option<f32>,
) -> Option<(f32, f32)> {
    let _ = (underline, strike);
    if text.trim().is_empty() || !size.is_finite() || size <= 0.0 {
        return None;
    }
    let size = size.clamp(1.0, 1000.0);
    let line_height = (size * 1.25).max(size + 1.0);
    let width_limit = wrap.filter(|w| w.is_finite() && *w > 0.0).unwrap_or(4096.0);
    let family = if font.trim().is_empty() {
        "Arial"
    } else {
        font.trim()
    };
    let mut attrs = Attrs::new().family(Family::Name(family));
    if bold {
        attrs = attrs.weight(Weight::BOLD);
    }
    if italic {
        attrs = attrs.style(Style::Italic);
    }
    attrs = attrs.color(Color::rgb(255, 255, 255));

    TEXT_ENGINE.with(|engine| {
        let mut engine = engine.borrow_mut();
        let font_system = &mut engine.font_system;
        let metrics = Metrics::new(size, line_height);
        let mut buffer = Buffer::new(font_system, metrics);
        let mut buffer = buffer.borrow_with(font_system);
        buffer.set_size(Some(width_limit.max(size)), None);
        buffer.set_text(text, &attrs, Shaping::Advanced, Some(align.cosmic()));

        let mut content_w: f32 = 0.0;
        let mut content_h: f32 = 0.0;
        for run in buffer.layout_runs() {
            content_w = content_w.max(run.line_w);
            content_h = content_h.max(run.line_top + line_height);
        }
        if content_w <= 0.0 || content_h <= 0.0 {
            None
        } else {
            Some((content_w, content_h))
        }
    })
}

/// Raw font bytes and the face index inside them for a family name, matched
/// case-insensitively against the shared font database. The index matters for
/// TTC/collection files, where several faces share one blob. Used to register
/// the same face with egui so the live text overlay draws the family the
/// rasterizer will commit.
pub fn font_data(family: &str) -> Option<(Vec<u8>, u32)> {
    let want = family.trim();
    if want.is_empty() {
        return None;
    }
    TEXT_ENGINE.with(|engine| {
        let engine = engine.borrow();
        let db = engine.font_system.db();
        let id = db
            .faces()
            .find(|face| {
                face.families
                    .iter()
                    .any(|(name, _)| name.eq_ignore_ascii_case(want))
            })
            .map(|face| face.id)?;
        db.with_face_data(id, |data, index| (data.to_vec(), index))
    })
}

/// Caret position for a character index, in the same unrotated raster
/// coordinates rasterize_text produces. Returns (x, top, height), with the
/// raster's +2 border offset already applied. Used to draw a caret over the
/// rotated live preview, which the axis-aligned TextEdit cannot show.
#[allow(clippy::too_many_arguments)] // mirrors the text recipe's style fields
pub fn caret_position(
    text: &str,
    size: f32,
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    align: TextAlign,
    font: &str,
    wrap: Option<f32>,
    char_index: usize,
) -> Option<(f32, f32, f32)> {
    let _ = (underline, strike);
    if !size.is_finite() || size <= 0.0 {
        return None;
    }
    let size = size.clamp(1.0, 1000.0);
    let line_height = (size * 1.25).max(size + 1.0);
    let width_limit = wrap.filter(|w| w.is_finite() && *w > 0.0).unwrap_or(4096.0);
    let family = if font.trim().is_empty() {
        "Arial"
    } else {
        font.trim()
    };
    let mut attrs = Attrs::new().family(Family::Name(family));
    if bold {
        attrs = attrs.weight(Weight::BOLD);
    }
    if italic {
        attrs = attrs.style(Style::Italic);
    }
    attrs = attrs.color(Color::rgb(255, 255, 255));

    let char_index = char_index.min(text.chars().count());
    let byte = text
        .char_indices()
        .nth(char_index)
        .map(|(index, _)| index)
        .unwrap_or(text.len());

    TEXT_ENGINE.with(|engine| {
        let mut engine = engine.borrow_mut();
        let font_system = &mut engine.font_system;
        let metrics = Metrics::new(size, line_height);
        let mut buffer = Buffer::new(font_system, metrics);
        let mut buffer = buffer.borrow_with(font_system);
        buffer.set_size(Some(width_limit.max(size)), None);
        let shaped = if text.is_empty() { " " } else { text };
        buffer.set_text(shaped, &attrs, Shaping::Advanced, Some(align.cosmic()));

        let mut line_starts = vec![0usize];
        for (index, ch) in shaped.char_indices() {
            if ch == '\n' {
                line_starts.push(index + 1);
            }
        }
        for run in buffer.layout_runs() {
            let base = line_starts.get(run.line_i).copied().unwrap_or(0);
            let mut x = None;
            let mut end = base;
            for glyph in run.glyphs {
                let start = base + glyph.start;
                end = base + glyph.end;
                if byte <= start {
                    x = Some(glyph.x);
                    break;
                }
                if byte <= end {
                    let span = (end - start).max(1) as f32;
                    let t = ((byte - start) as f32 / span).clamp(0.0, 1.0);
                    x = Some(glyph.x + glyph.w * t);
                    break;
                }
            }
            if x.is_none() && byte == end {
                x = Some(run.line_w);
            }
            if let Some(x) = x {
                return Some((x + 2.0, run.line_top + 2.0, line_height));
            }
        }
        Some((2.0, 2.0, line_height))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rich_runs_keep_per_run_styles() {
        let lines = vec![vec![
            RunStyle {
                text: "Red".into(),
                size: 20.0,
                color: [200, 10, 10],
                bold: true,
                italic: false,
                underline: false,
                strike: false,
                font: "Arial".into(),
            },
            RunStyle {
                text: "Blue".into(),
                size: 12.0,
                color: [10, 10, 200],
                bold: false,
                italic: true,
                underline: true,
                strike: false,
                font: "Georgia".into(),
            },
        ]];
        let out = rasterize_runs(&lines, TextAlign::Left, None).expect("rich run raster");
        assert!(out.rgba.chunks(4).any(|p| p[3] > 0 && p[0] > p[2]));
        assert!(out.rgba.chunks(4).any(|p| p[3] > 0 && p[2] > p[0]));
    }

    #[test]
    fn rasterizes_visible_pixels() {
        let out = rasterize_text(
            "Hello",
            32.0,
            [10, 20, 30],
            false,
            false,
            false,
            false,
            TextAlign::Left,
            "Arial",
            None,
        )
        .expect("text should rasterize");
        assert!(out.width > 10 && out.height > 10);
        assert!(out.rgba.chunks(4).any(|p| p[3] > 0));
        assert!(out.rgba.chunks(4).filter(|p| p[3] > 0).any(|p| p[0] > 0));
    }

    #[test]
    fn font_families_are_sorted_and_non_empty() {
        let fonts = font_families();
        assert!(!fonts.is_empty());
        assert!(fonts.windows(2).all(|pair| pair[0] <= pair[1]));
    }

    #[test]
    fn rejects_non_font_data() {
        assert!(load_font(vec![0_u8; 64]).is_err());
        assert!(load_font(Vec::new()).is_err());
    }

    #[test]
    fn loads_a_real_font_when_available() {
        let Ok(data) = std::fs::read("C:/Windows/Fonts/arial.ttf") else {
            return;
        };
        let family = load_font(data).expect("Arial should load");
        assert!(!family.is_empty());
        assert!(font_families().contains(&family));
        assert!(rasterize_text(
            "Loaded face",
            24.0,
            [0, 0, 0],
            false,
            false,
            false,
            false,
            TextAlign::Left,
            &family,
            None,
        )
        .is_some());
    }

    #[test]
    fn empty_text_is_rejected() {
        assert!(rasterize_text(
            "   ",
            32.0,
            [0, 0, 0],
            false,
            false,
            false,
            false,
            TextAlign::Left,
            "Arial",
            None
        )
        .is_none());
    }

    #[test]
    fn newlines_make_a_taller_image() {
        let one = rasterize_text(
            "one",
            24.0,
            [0, 0, 0],
            false,
            false,
            false,
            false,
            TextAlign::Left,
            "Arial",
            None,
        )
        .unwrap();
        let two = rasterize_text(
            "one\ntwo",
            24.0,
            [0, 0, 0],
            false,
            false,
            false,
            false,
            TextAlign::Left,
            "Arial",
            None,
        )
        .unwrap();
        assert!(two.height > one.height);
    }

    #[test]
    fn underline_and_strike_add_ink_rows() {
        let plain = rasterize_text(
            "Hg",
            48.0,
            [0, 0, 0],
            false,
            false,
            false,
            false,
            TextAlign::Left,
            "Arial",
            None,
        )
        .unwrap();
        let underlined = rasterize_text(
            "Hg",
            48.0,
            [0, 0, 0],
            false,
            false,
            true,
            false,
            TextAlign::Left,
            "Arial",
            None,
        )
        .unwrap();
        let struck = rasterize_text(
            "Hg",
            48.0,
            [0, 0, 0],
            false,
            false,
            false,
            true,
            TextAlign::Left,
            "Arial",
            None,
        )
        .unwrap();
        let ink = |r: &RasterText| r.rgba.chunks(4).filter(|p| p[3] > 0).count();
        assert!(ink(&underlined) > ink(&plain));
        assert!(ink(&struck) > ink(&plain));
    }

    fn be_u16(bytes: &[u8], at: usize) -> u16 {
        u16::from_be_bytes([bytes[at], bytes[at + 1]])
    }

    fn be_u32(bytes: &[u8], at: usize) -> u32 {
        u32::from_be_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
    }

    fn woff1_from_sfnt(ttf: &[u8]) -> Vec<u8> {
        use flate2::write::ZlibEncoder;
        use flate2::Compression;
        use std::io::Write;

        let num_tables = be_u16(ttf, 4) as usize;
        let mut tables = Vec::with_capacity(num_tables);
        let mut total_sfnt = 12 + 16 * num_tables;
        for i in 0..num_tables {
            let at = 12 + 16 * i;
            let tag = be_u32(ttf, at);
            let checksum = be_u32(ttf, at + 4);
            let offset = be_u32(ttf, at + 8) as usize;
            let length = be_u32(ttf, at + 12) as usize;
            let data = ttf[offset..offset + length].to_vec();
            total_sfnt += (length + 3) & !3;
            tables.push((tag, checksum, data));
        }

        let mut directory = Vec::with_capacity(20 * num_tables);
        let mut payload = Vec::new();
        let data_start = 44 + 20 * num_tables;
        for (tag, checksum, data) in &tables {
            let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
            encoder.write_all(data).unwrap();
            let compressed = encoder.finish().unwrap();
            let stored = if compressed.len() < data.len() {
                compressed
            } else {
                data.clone()
            };
            directory.extend_from_slice(&tag.to_be_bytes());
            directory.extend_from_slice(&((data_start + payload.len()) as u32).to_be_bytes());
            directory.extend_from_slice(&(stored.len() as u32).to_be_bytes());
            directory.extend_from_slice(&(data.len() as u32).to_be_bytes());
            directory.extend_from_slice(&checksum.to_be_bytes());
            payload.extend_from_slice(&stored);
            while payload.len() % 4 != 0 {
                payload.push(0);
            }
        }

        let length = (44 + directory.len() + payload.len()) as u32;
        let mut out = Vec::with_capacity(length as usize);
        out.extend_from_slice(b"wOFF");
        out.extend_from_slice(&be_u32(ttf, 0).to_be_bytes());
        out.extend_from_slice(&length.to_be_bytes());
        out.extend_from_slice(&(num_tables as u16).to_be_bytes());
        out.extend_from_slice(&0u16.to_be_bytes());
        out.extend_from_slice(&(total_sfnt as u32).to_be_bytes());
        out.extend_from_slice(&1u16.to_be_bytes());
        out.extend_from_slice(&0u16.to_be_bytes());
        out.extend_from_slice(&0u32.to_be_bytes());
        out.extend_from_slice(&0u32.to_be_bytes());
        out.extend_from_slice(&0u32.to_be_bytes());
        out.extend_from_slice(&0u32.to_be_bytes());
        out.extend_from_slice(&0u32.to_be_bytes());
        out.extend_from_slice(&directory);
        out.extend_from_slice(&payload);
        out
    }

    #[test]
    fn decodes_a_woff1_font() {
        let Ok(ttf) = std::fs::read("C:/Windows/Fonts/arial.ttf") else {
            return;
        };
        let woff = woff1_from_sfnt(&ttf);
        let family = load_font(woff).expect("WOFF1 should decode and load");
        assert_eq!(family, "Arial");
        assert!(font_families().iter().any(|f| f == "Arial"));
    }

    #[test]
    fn decodes_a_woff2_fixture() {
        let data = include_bytes!("../tests/data/roboto-regular.woff2").to_vec();
        let family = load_font(data).expect("Roboto WOFF2 should load");
        assert_eq!(family, "Roboto");
        assert!(font_families().contains(&family));
        assert!(rasterize_text(
            "WOFF2",
            24.0,
            [0, 0, 0],
            false,
            false,
            false,
            false,
            TextAlign::Left,
            &family,
            None,
        )
        .is_some());
    }

    #[test]
    fn rejects_malformed_woff() {
        assert!(load_font(b"wOFFnot-a-font".to_vec()).is_err());
        assert!(load_font(b"wOF2not-a-font".to_vec()).is_err());
    }
}
