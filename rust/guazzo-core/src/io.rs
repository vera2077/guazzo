//! Native project format v1 (`.guazzo.json`) — port of `src/engine/io.ts`.
//!
//! One JSON file: manifest, layer tree, recipes, and every allocated tile as
//! base64. Bounds are shared with the importer: a hand-edited file is refused
//! before it can allocate the canvas it names.

use serde_json::{json, Map, Value};

use crate::docmeta::{MAX_DIM, MAX_JSON_BYTES, MAX_PIXELS};
use crate::document::{Document, Layer, LayerId, LayerKind, LAYER_BLEND_MODES};
use crate::effects::normalize_layer_effects;
use crate::filter_stack::{normalize_recipe, MAX_FILTER_RECIPES};
use crate::full_transform::SmartPlacement;
use crate::smart::SmartSource;
use crate::tile::{TileGrid, TILE_BYTES};

pub const MAX_PROJECT_LAYERS: usize = 2000;
pub const MAX_TILES_PER_LAYER: usize = 4096;
pub const MAX_PROJECT_TILES: usize = 512;
pub const PROJECT_FORMAT: &str = "guazzo-project";
pub const PROJECT_VERSION: u32 = 1;
const MAX_WARNINGS: usize = 40;
const SMART_META_CAP: usize = 2 * 1024 * 1024;

pub struct ProjectLoad {
    pub doc: Document,
    pub warnings: Vec<String>,
}

impl std::fmt::Debug for ProjectLoad {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProjectLoad")
            .field("width", &self.doc.width)
            .field("height", &self.doc.height)
            .field("layers", &self.doc.layers.len())
            .field("warnings", &self.warnings)
            .finish()
    }
}

impl ProjectLoad {
    fn warn(&mut self, line: impl Into<String>) {
        if self.warnings.len() < MAX_WARNINGS {
            self.warnings.push(line.into());
        } else if self.warnings.len() == MAX_WARNINGS {
            self.warnings
                .push("… further repairs were not listed".into());
        }
    }
}

/// How many 256 px tiles a document needs, across every layer and mask.
pub fn project_tile_count(doc: &Document) -> usize {
    fn walk(layers: &[Layer]) -> usize {
        layers
            .iter()
            .map(|l| {
                l.grid.allocated()
                    + l.mask.as_ref().map(|m| m.allocated()).unwrap_or(0)
                    + walk(&l.children)
            })
            .sum()
    }
    walk(&doc.layers)
}

/// Base64 text one tile costs, used to keep the tile and byte budgets equal.
pub fn project_byte_estimate(tiles: usize) -> usize {
    tiles.saturating_mul(349_528)
}

/// Base64 bytes the smart-object sources add to a project file.
pub fn project_smart_bytes(doc: &Document) -> usize {
    fn walk(layers: &[Layer]) -> usize {
        layers
            .iter()
            .map(|l| {
                let own = l
                    .smart
                    .as_ref()
                    .map(|s| {
                        let px = (s.width.max(0) as u128) * (s.height.max(0) as u128) * 4;
                        usize::try_from(px.div_ceil(3) * 4).unwrap_or(usize::MAX)
                    })
                    .unwrap_or(0);
                own + walk(&l.children)
            })
            .sum()
    }
    walk(&doc.layers)
}

fn thousands(n: i64) -> String {
    let neg = n < 0;
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    if neg {
        format!("-{out}")
    } else {
        out
    }
}

fn mb_text(bytes: usize) -> String {
    format!(
        "{} MB",
        thousands((bytes as f64 / (1024.0 * 1024.0)).round() as i64)
    )
}

/// The message a save shows when a document is past the shared ceiling.
pub fn project_tile_refusal(tiles: usize, smart_bytes: usize) -> Option<String> {
    let bytes = project_byte_estimate(tiles).saturating_add(smart_bytes);
    if tiles <= MAX_PROJECT_TILES && bytes <= MAX_JSON_BYTES {
        return None;
    }
    Some(format!(
        "This document needs {} tile slots and {} with its smart-object sources; Guazzo saves up to {} slots and {}. Merge or flatten layers, reduce the canvas, or rasterize a smart object, then save again.",
        thousands(tiles as i64),
        mb_text(bytes),
        thousands(MAX_PROJECT_TILES as i64),
        mb_text(MAX_JSON_BYTES)
    ))
}

// ---- base64 ---------------------------------------------------------------

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn b64_value(c: u8) -> Option<u8> {
    match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

pub fn bytes_to_base64(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(B64[(n >> 18) as usize & 63] as char);
        out.push(B64[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            B64[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            B64[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

pub fn base64_to_bytes(b64: &str, expected: usize) -> Result<Vec<u8>, String> {
    let s = b64.as_bytes();
    if s.is_empty() || s.len() % 4 != 0 {
        return Err(format!("io: tile data length {}, expected {expected}", 0));
    }
    let pad = if s.ends_with(b"==") {
        2
    } else if s.ends_with(b"=") {
        1
    } else {
        0
    };
    let mut out = Vec::with_capacity(s.len() / 4 * 3 - pad);
    for (i, chunk) in s.chunks(4).enumerate() {
        let last = i + 1 == s.len() / 4;
        let mut vals = [0u8; 4];
        for (k, &c) in chunk.iter().enumerate() {
            vals[k] = if (last && k >= 4 - pad) || c == b'=' && last {
                0
            } else {
                b64_value(c).ok_or_else(|| "io: tile data is not valid base64".to_string())?
            };
        }
        let n = ((vals[0] as u32) << 18)
            | ((vals[1] as u32) << 12)
            | ((vals[2] as u32) << 6)
            | vals[3] as u32;
        out.push((n >> 16) as u8);
        if !last || pad < 2 {
            out.push((n >> 8) as u8);
        }
        if !last || pad == 0 {
            out.push(n as u8);
        }
    }
    if out.len() != expected {
        return Err(format!(
            "io: tile data length {}, expected {expected}",
            out.len()
        ));
    }
    Ok(out)
}

// ---- serialize ------------------------------------------------------------

fn serialize_tiles(grid: &TileGrid) -> Vec<Value> {
    let mut out = Vec::new();
    let (w, h) = (grid.width() as i64, grid.height() as i64);
    grid.for_each_tile_in_rect_ref(0, 0, w, h, |tile, rect| {
        out.push(json!({
            "tx": rect.bx / 256,
            "ty": rect.by / 256,
            "data": bytes_to_base64(&tile.data[..]),
        }));
    });
    out
}

fn serialize_layer(layer: &Layer, include_pixels: bool, include_smart: bool) -> Value {
    let mut o = Map::new();
    o.insert("name".into(), json!(layer.name));
    o.insert("visible".into(), json!(layer.visible));
    o.insert("opacity".into(), json!(layer.opacity));
    o.insert("blendMode".into(), json!(layer.blend_mode));
    o.insert("locked".into(), json!(layer.locked));
    o.insert(
        "tiles".into(),
        if include_pixels {
            Value::Array(serialize_tiles(&layer.grid))
        } else {
            Value::Array(Vec::new())
        },
    );
    if layer.kind != LayerKind::Pixel {
        let kind = match layer.kind {
            LayerKind::Adjust => "adjust",
            LayerKind::Fill => "fill",
            LayerKind::Group => "group",
            LayerKind::Pixel => "pixel",
        };
        o.insert("kind".into(), json!(kind));
    }
    if let Some(text) = &layer.text_data {
        o.insert("text".into(), text.clone());
    }
    if include_pixels {
        if let Some(mask) = &layer.mask {
            o.insert("mask".into(), Value::Array(serialize_tiles(mask)));
        }
    }
    if layer.mask_hide == Some(true) {
        o.insert("maskHide".into(), json!(true));
    }
    if layer.clip_to_below == Some(true) {
        o.insert("clip".into(), json!(true));
    }
    if let Some(group) = &layer.group_id {
        if !group.is_empty() && group.len() <= 24 {
            o.insert("group".into(), json!(group));
        }
    }
    if let Some(adjust) = &layer.adjust {
        o.insert("adjust".into(), adjust.clone());
    }
    if let Some(fill) = &layer.fill {
        o.insert("fill".into(), json!(fill.color));
        if let Some(g) = &fill.gradient {
            o.insert(
                "fillGradient".into(),
                serde_json::to_value(g).unwrap_or(Value::Null),
            );
        }
        if let Some(p) = &fill.pattern {
            o.insert(
                "fillPattern".into(),
                serde_json::to_value(p).unwrap_or(Value::Null),
            );
        }
    }
    if let Some(smart) = &layer.smart {
        if include_pixels || (include_smart && smart.data.len() <= SMART_META_CAP) {
            o.insert(
                "smart".into(),
                json!({
                    "width": smart.width,
                    "height": smart.height,
                    "data": bytes_to_base64(&smart.data),
                }),
            );
        } else if !include_pixels && include_smart {
            o.insert("smartDropped".into(), json!(true));
        }
    }
    // Mirrors `#[serde(default, skip_serializing_if = "Option::is_none")]`:
    // a layer with no placement writes no key, so older transcripts are unchanged.
    if let Some(placement) = &layer.smart_placement {
        o.insert("smartPlacement".into(), json!(placement.matrix));
    }
    if let Some(fx) = &layer.effects {
        o.insert(
            "effects".into(),
            serde_json::to_value(fx).unwrap_or(Value::Null),
        );
    }
    // Omit the key when empty so old transcripts stay byte-identical.
    if !layer.filter_stack.is_empty() {
        o.insert(
            "filterStack".into(),
            json!(layer
                .filter_stack
                .iter()
                .take(MAX_FILTER_RECIPES)
                .map(|recipe| json!({
                    "id": recipe.id,
                    "amount": recipe.amount,
                    "enabled": recipe.enabled,
                }))
                .collect::<Vec<_>>()),
        );
    }
    if layer.pass_through == Some(true) {
        o.insert("passThrough".into(), json!(true));
    }
    if layer.kind == LayerKind::Group {
        o.insert(
            "children".into(),
            Value::Array(
                layer
                    .children
                    .iter()
                    .map(|child| serialize_layer(child, include_pixels, include_smart))
                    .collect(),
            ),
        );
    }
    Value::Object(o)
}

pub fn serialize_project(doc: &Document, name: &str) -> Value {
    json!({
        "format": PROJECT_FORMAT,
        "version": PROJECT_VERSION,
        "name": name,
        "width": doc.width,
        "height": doc.height,
        "layers": doc.layers.iter().map(|l| serialize_layer(l, true, true)).collect::<Vec<_>>(),
    })
}

/// Autosave v2 metadata: the tree and every recipe, but no tile bytes.
pub fn serialize_project_meta(doc: &Document, name: &str) -> Value {
    json!({
        "format": PROJECT_FORMAT,
        "version": PROJECT_VERSION,
        "name": name,
        "width": doc.width,
        "height": doc.height,
        "layers": doc.layers.iter().map(|l| serialize_layer(l, false, true)).collect::<Vec<_>>(),
    })
}

// ---- deserialize ----------------------------------------------------------

fn count_nodes(list: &[Value]) -> Result<usize, String> {
    let mut n = 0usize;
    for raw in list {
        if !raw.is_object() {
            return Err("session: a layer entry is not an object".into());
        }
        n += 1;
        if let Some(kids) = raw.get("children").and_then(Value::as_array) {
            n += count_nodes(kids)?;
        }
    }
    Ok(n)
}

fn object(v: &Value) -> Option<&Map<String, Value>> {
    v.as_object()
}

fn clamp_num(v: Option<&Value>, lo: f64, hi: f64) -> Option<f64> {
    let n = v?.as_f64()?;
    if !n.is_finite() {
        return None;
    }
    Some(n.clamp(lo, hi))
}

fn parse_seg(s: &Value) -> Option<Value> {
    let sg = object(s)?;
    let text = sg.get("text")?.as_str()?;
    let mut out = Map::new();
    out.insert("text".into(), json!(text));
    out.insert(
        "bold".into(),
        json!(sg.get("bold") == Some(&Value::Bool(true))),
    );
    out.insert(
        "italic".into(),
        json!(sg.get("italic") == Some(&Value::Bool(true))),
    );
    out.insert(
        "underline".into(),
        json!(sg.get("underline") == Some(&Value::Bool(true))),
    );
    out.insert(
        "strike".into(),
        json!(sg.get("strike") == Some(&Value::Bool(true))),
    );
    out.insert(
        "font".into(),
        json!(sg.get("font").and_then(Value::as_str).unwrap_or("Arial")),
    );
    if let Some(size) = sg.get("size").and_then(Value::as_f64) {
        if (1.0..=1000.0).contains(&size) {
            out.insert("size".into(), json!(size));
        }
    }
    if let Some(col) = sg.get("color").and_then(Value::as_array) {
        if col.len() == 3
            && col.iter().all(|v| {
                v.as_f64()
                    .map(|n| (0.0..=255.0).contains(&n))
                    .unwrap_or(false)
            })
        {
            out.insert("color".into(), json!(col));
        }
    }
    Some(Value::Object(out))
}

fn parse_text_meta(v: &Value) -> Option<Value> {
    let m = object(v)?;
    m.get("x")?.as_f64()?;
    m.get("y")?.as_f64()?;
    m.get("w")?.as_f64()?;
    m.get("h")?.as_f64()?;
    m.get("size")?.as_f64()?;
    let color = m.get("color")?.as_array()?;
    if color.len() != 3 {
        return None;
    }
    let mut lines: Vec<Value> = Vec::new();
    if let Some(raw_lines) = m.get("lines").and_then(Value::as_array) {
        for ln in raw_lines {
            let mut line = Vec::new();
            for s in ln.as_array()? {
                line.push(parse_seg(s)?);
            }
            lines.push(Value::Array(line));
        }
    } else {
        let raw_segs = m.get("segs").and_then(Value::as_array)?;
        let mut line = Vec::new();
        for s in raw_segs {
            line.push(parse_seg(s)?);
        }
        lines.push(Value::Array(line));
    }
    let size = clamp_num(m.get("size"), 1.0, 1000.0)?;
    let x = clamp_num(m.get("x"), -MAX_DIM, MAX_DIM)?;
    let y = clamp_num(m.get("y"), -MAX_DIM, MAX_DIM)?;
    let w = clamp_num(m.get("w"), 1.0, MAX_DIM)?;
    let h = clamp_num(m.get("h"), 1.0, MAX_DIM)?;
    let wrap = m
        .get("wrap")
        .and_then(Value::as_f64)
        .filter(|n| *n > 0.0)
        .and_then(|_| clamp_num(m.get("wrap"), 1.0, MAX_DIM));
    let box_h = m
        .get("boxH")
        .and_then(Value::as_f64)
        .filter(|n| *n > 0.0)
        .and_then(|_| clamp_num(m.get("boxH"), 1.0, MAX_DIM));
    let mut out = Map::new();
    out.insert("lines".into(), Value::Array(lines));
    out.insert("x".into(), json!(x));
    out.insert("y".into(), json!(y));
    out.insert("w".into(), json!(w));
    out.insert("h".into(), json!(h));
    if let Some(wrap) = wrap {
        out.insert("wrap".into(), json!(wrap));
    }
    if let Some(box_h) = box_h {
        out.insert("boxH".into(), json!(box_h));
    }
    if let Some(align) = m.get("align").and_then(Value::as_str) {
        if matches!(align, "center" | "right" | "justify") {
            out.insert("align".into(), json!(align));
        }
    }
    out.insert("size".into(), json!(size));
    out.insert(
        "color".into(),
        json!([
            color[0].as_f64().unwrap_or(0.0),
            color[1].as_f64().unwrap_or(0.0),
            color[2].as_f64().unwrap_or(0.0),
        ]),
    );
    Some(Value::Object(out))
}

fn parse_smart(v: &Value, name: &str, load: &mut ProjectLoad) -> Option<SmartSource> {
    let o = object(v)?;
    let w = o.get("width").and_then(Value::as_f64);
    let h = o.get("height").and_then(Value::as_f64);
    let data = o.get("data").and_then(Value::as_str);
    let (Some(w), Some(h), Some(data)) = (w, h, data) else {
        load.warn(format!(
            "layer \"{name}\": smart-object source has an impossible size — dropped"
        ));
        return None;
    };
    let w_int = (1.0..=MAX_DIM).contains(&w) && w.fract() == 0.0;
    let h_int = (1.0..=MAX_DIM).contains(&h) && h.fract() == 0.0;
    let expected = (w.round() as i64).max(0) * (h.round() as i64).max(0) * 4;
    if !w_int || !h_int || expected > 512 * 1024 * 1024 {
        load.warn(format!(
            "layer \"{name}\": smart-object source has an impossible size — dropped"
        ));
        return None;
    }
    match base64_to_bytes(data, expected as usize) {
        Ok(bytes) => Some(SmartSource {
            width: w as i64,
            height: h as i64,
            data: bytes,
        }),
        Err(_) => {
            load.warn(format!(
                "layer \"{name}\": smart-object source could not be decoded — the pixels are kept, the source is not"
            ));
            None
        }
    }
}

fn restore_tiles(
    grid: &mut TileGrid,
    tiles: &Value,
    name: &str,
    mask: bool,
    decoded: &mut usize,
    load: &mut ProjectLoad,
) -> Result<(), String> {
    let list = match tiles.as_array() {
        Some(list) => list,
        None => return Ok(()),
    };
    if list.len() > MAX_TILES_PER_LAYER {
        return Err(format!(
            "io: layer \"{name}\" has {} {}tiles — the limit is {MAX_TILES_PER_LAYER}",
            list.len(),
            if mask { "mask " } else { "" }
        ));
    }
    let mut skipped = 0usize;
    for t in list {
        let (Some(tx), Some(ty), Some(data)) = (
            t.get("tx").and_then(Value::as_f64),
            t.get("ty").and_then(Value::as_f64),
            t.get("data").and_then(Value::as_str),
        ) else {
            skipped += 1;
            continue;
        };
        if tx.fract() != 0.0 || ty.fract() != 0.0 || tx < 0.0 || ty < 0.0 {
            skipped += 1;
            continue;
        }
        if data.is_empty() {
            *decoded += 1;
            if *decoded > MAX_PROJECT_TILES {
                return Err(format!(
                    "io: project needs more than {MAX_PROJECT_TILES} tiles (256 MB of pixels) — refused before allocating"
                ));
            }
            skipped += 1;
            continue;
        }
        *decoded += 1;
        if *decoded > MAX_PROJECT_TILES {
            return Err(format!(
                "io: project needs more than {MAX_PROJECT_TILES} tiles (256 MB of pixels) — refused before allocating"
            ));
        }
        let Some(tile) = grid.tile(tx as i64, ty as i64, true) else {
            skipped += 1;
            continue;
        };
        match base64_to_bytes(data, TILE_BYTES) {
            Ok(bytes) => {
                tile.data.copy_from_slice(&bytes);
                tile.version += 1;
            }
            Err(_) => skipped += 1,
        }
    }
    if skipped > 0 {
        load.warn(format!(
            "layer \"{name}\": {skipped} {}tile{} could not be restored{}",
            if mask { "mask " } else { "" },
            if skipped == 1 { "" } else { "s" },
            if mask {
                ""
            } else {
                " (damaged or out of bounds)"
            }
        ));
    }
    Ok(())
}

fn load_layer(
    doc: &mut Document,
    parent: Option<LayerId>,
    l: &Value,
    decoded: &mut usize,
    load: &mut ProjectLoad,
) -> Result<(), String> {
    let o = object(l).ok_or("io: layer entry is not an object")?;
    let name = o
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("Layer")
        .to_string();
    let kind_raw = o.get("kind").and_then(Value::as_str);
    let is_group = kind_raw == Some("group") && o.get("children").is_some_and(Value::is_array);
    let kind = match kind_raw {
        Some("adjust") => "adjust",
        Some("fill") => "fill",
        _ => "pixel",
    };
    if let Some(k) = kind_raw {
        if !matches!(k, "pixel" | "adjust" | "fill" | "group") {
            load.warn(format!(
                "layer \"{name}\": unknown kind \"{k}\" — loaded as a pixel layer"
            ));
        }
    }
    if kind_raw == Some("adjust") && kind == "pixel" {
        load.warn(format!(
            "layer \"{name}\": adjustment recipe was unreadable — loaded as a pixel layer"
        ));
    }
    if kind_raw == Some("fill") && kind == "pixel" {
        load.warn(format!(
            "layer \"{name}\": fill colour was unreadable — loaded as a pixel layer"
        ));
    }
    let id = if is_group {
        match parent {
            Some(p) => doc.add_group_to(p, &name)?,
            None => doc.add_group(&name),
        }
    } else {
        let id = if kind == "adjust" {
            match o.get("adjust").filter(|v| v.is_object()) {
                Some(spec) => doc.add_adjust_layer(spec.clone()),
                None => doc.add_layer(&name),
            }
        } else if kind == "fill" {
            let fill = o.get("fill").and_then(Value::as_array);
            if let Some(fill) = fill.filter(|f| f.len() == 3) {
                let color = [
                    fill[0].as_f64().unwrap_or(0.0) as u8,
                    fill[1].as_f64().unwrap_or(0.0) as u8,
                    fill[2].as_f64().unwrap_or(0.0) as u8,
                ];
                let grad = o
                    .get("fillGradient")
                    .filter(|g| g.get("stops").map(Value::is_array).unwrap_or(false));
                doc.add_fill_layer(color, &name, grad.cloned(), o.get("fillPattern").cloned())
            } else {
                doc.add_layer(&name)
            }
        } else {
            doc.add_layer(&name)
        };
        if let Some(p) = parent {
            let layer = doc
                .remove_layer(id)
                .ok_or_else(|| "io: created layer vanished".to_string())?;
            doc.insert_layer(Some(p), layer, i64::MAX)?;
        }
        id
    };

    {
        let layer = doc
            .find_mut(id)
            .ok_or_else(|| "io: created layer vanished".to_string())?;
        let is_group_now = layer.kind == LayerKind::Group;
        if is_group_now || kind != "pixel" || is_group {
            layer.name = name.clone();
        }
        if is_group && o.get("passThrough") == Some(&Value::Bool(true)) {
            layer.pass_through = Some(true);
        }
        if o.get("clip") == Some(&Value::Bool(true)) {
            layer.clip_to_below = Some(true);
        }
        if o.get("maskHide") == Some(&Value::Bool(true)) {
            layer.mask_hide = Some(true);
        }
        if let Some(g) = o.get("group").and_then(Value::as_str) {
            if !g.is_empty() && g.len() <= 24 {
                layer.group_id = Some(g.to_string());
            }
        }
        layer.visible = o.get("visible") != Some(&Value::Bool(false));
        match o.get("opacity").and_then(Value::as_f64) {
            Some(op) if (0.0..=1.0).contains(&op) => layer.opacity = op,
            _ => {
                if let Some(raw) = o.get("opacity") {
                    load.warn(format!(
                        "layer \"{name}\": opacity {} is not 0–1 — using 100%",
                        raw
                    ));
                }
                layer.opacity = 1.0;
            }
        }
        match o.get("blendMode").and_then(Value::as_str) {
            Some(mode) if LAYER_BLEND_MODES.contains(&mode) => {
                layer.blend_mode = mode.to_string();
            }
            other => {
                if let Some(raw) = o.get("blendMode") {
                    if raw.as_str() != Some("normal") {
                        let shown = raw.as_str().unwrap_or_default();
                        load.warn(format!(
                            "layer \"{name}\": unknown blend mode \"{shown}\" — using Normal"
                        ));
                    }
                }
                let _ = other;
                layer.blend_mode = "normal".into();
            }
        }
        layer.locked = o.get("locked") == Some(&Value::Bool(true));
        if let Some(raw_text) = o.get("text") {
            if let Some(meta) = parse_text_meta(raw_text) {
                layer.text_data = Some(meta);
            } else if kind == "pixel" {
                load.warn(format!(
                    "layer \"{name}\": text metadata was unreadable — the pixels are kept, editing is not"
                ));
            }
        }
        if let Some(raw) = o.get("effects") {
            match normalize_layer_effects(Some(raw)) {
                Some(fx) => layer.effects = Some(fx),
                None => load.warn(format!(
                    "layer \"{name}\": layer styles were unreadable — the pixels are kept, the style is not"
                )),
            }
        }
        if o.get("smartDropped") == Some(&Value::Bool(true)) {
            load.warn(format!(
                "layer \"{name}\": smart-object source was too large for the crash snapshot — restored as pixels"
            ));
        }
        if let Some(raw) = o.get("smart") {
            if let Some(src) = parse_smart(raw, &name, load) {
                layer.smart = Some(src);
            }
        }
        if let Some(raw) = o.get("smartPlacement") {
            match serde_json::from_value::<[[f64; 3]; 3]>(raw.clone()) {
                Ok(matrix)
                    if matrix.iter().flatten().all(|v| v.is_finite()) && matrix[2][2] == 1.0 =>
                {
                    layer.smart_placement = Some(SmartPlacement { matrix });
                }
                _ => load.warn(format!(
                    "layer \"{name}\": smart-object placement was unreadable — the pixels are kept"
                )),
            }
        }
        if let Some(raw_stack) = o.get("filterStack").and_then(Value::as_array) {
            let cap = raw_stack.len().min(MAX_FILTER_RECIPES);
            for raw in &raw_stack[..cap] {
                let Some(obj) = raw.as_object() else {
                    load.warn(format!(
                        "layer \"{name}\": a filter step was unreadable — skipped"
                    ));
                    continue;
                };
                let id = obj.get("id").and_then(Value::as_str).unwrap_or("");
                let amount = obj
                    .get("amount")
                    .and_then(Value::as_f64)
                    .unwrap_or(f64::NAN);
                let enabled = obj.get("enabled").and_then(Value::as_bool).unwrap_or(true);
                match normalize_recipe(id, amount, enabled) {
                    Some(recipe) => layer.filter_stack.push(recipe),
                    None => load.warn(format!(
                        "layer \"{name}\": filter \"{id}\" was unknown or unreadable — skipped"
                    )),
                }
            }
            if raw_stack.len() > MAX_FILTER_RECIPES {
                load.warn(format!(
                    "layer \"{name}\": filter stack was capped at {MAX_FILTER_RECIPES} steps"
                ));
            }
        }
    }

    {
        let layer = doc
            .find_mut(id)
            .ok_or_else(|| "io: created layer vanished".to_string())?;
        if let Some(tiles) = o.get("tiles") {
            restore_tiles(&mut layer.grid, tiles, &name, false, decoded, load)?;
        }
    }

    if let Some(mask_tiles) = o.get("mask") {
        if mask_tiles.as_array().is_some_and(|m| !m.is_empty()) {
            if let Some(mask) = doc.attach_mask(id) {
                restore_tiles(mask, mask_tiles, &name, true, decoded, load)?;
            }
        }
    }

    if is_group {
        if let Some(children) = o.get("children").and_then(Value::as_array) {
            for child in children {
                load_layer(doc, Some(id), child, decoded, load)?;
            }
        }
    }
    Ok(())
}

pub fn deserialize_project(json: &Value) -> Result<ProjectLoad, String> {
    let raw_layers = json.get("layers");
    if let Some(list) = raw_layers.and_then(Value::as_array) {
        let n = count_nodes(list)?;
        if n > MAX_PROJECT_LAYERS {
            return Err(format!(
                "io: project has {n} layers — the limit is {MAX_PROJECT_LAYERS}"
            ));
        }
    }
    let valid = json.is_object()
        && json.get("format").and_then(Value::as_str) == Some(PROJECT_FORMAT)
        && json
            .get("version")
            .and_then(Value::as_u64)
            .map(|v| v <= PROJECT_VERSION as u64)
            .unwrap_or(false)
        && json.get("width").and_then(Value::as_i64).is_some()
        && json.get("height").and_then(Value::as_i64).is_some()
        && raw_layers.map(Value::is_array).unwrap_or(false);
    if !valid {
        return Err("io: not a valid guazzo project file".into());
    }
    let width = json["width"].as_i64().unwrap_or(0);
    let height = json["height"].as_i64().unwrap_or(0);
    if width <= 0 || height <= 0 {
        return Err("io: not a valid guazzo project file".into());
    }
    if width > MAX_DIM as i64 || height > MAX_DIM as i64 {
        return Err(format!(
            "io: project is too large ({width} × {height}) — the canvas limit is {} × {}",
            MAX_DIM as i64, MAX_DIM as i64
        ));
    }
    if (width as f64) * (height as f64) > MAX_PIXELS {
        return Err(format!(
            "io: project is too large ({width} × {height} = {} MP) — the pixel limit is {} MP",
            (((width as f64) * (height as f64)) / 1e6).round() as i64,
            (MAX_PIXELS / 1e6) as i64
        ));
    }
    let mut doc = Document::new(width, height).map_err(|e| e.to_string())?;
    let mut load = ProjectLoad {
        doc: Document::new(width, height).map_err(|e| e.to_string())?,
        warnings: Vec::new(),
    };
    if let Some(v) = json.get("version").and_then(Value::as_u64) {
        if v < PROJECT_VERSION as u64 {
            load.warn(format!(
                "file format v{v} was upgraded to v{PROJECT_VERSION}"
            ));
        }
    }
    let mut decoded = 0usize;
    let empty = Vec::new();
    let list = raw_layers.and_then(Value::as_array).unwrap_or(&empty);
    for l in list {
        load_layer(&mut doc, None, l, &mut decoded, &mut load)?;
    }
    load.doc = doc;
    Ok(load)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::mask_at;

    fn sample_doc() -> Document {
        let mut doc = Document::new(600, 600).unwrap();
        doc.add_background("Background");
        let l1 = doc.add_layer("Layer 1");
        let layer = doc.find_mut(l1).unwrap();
        layer.grid.fill_rect(10, 10, 40, 40, [255, 0, 0, 255]);
        let l2 = doc.add_layer("Layer 2");
        let layer = doc.find_mut(l2).unwrap();
        layer.grid.fill_rect(100, 100, 200, 50, [0, 0, 255, 255]);
        layer.opacity = 0.5;
        layer.blend_mode = "multiply".into();
        layer.visible = false;
        doc
    }

    fn roundtrip(doc: &Document) -> ProjectLoad {
        let json = serialize_project(doc, "test");
        let text = serde_json::to_string(&json).unwrap();
        deserialize_project(&serde_json::from_str(&text).unwrap()).unwrap()
    }

    #[test]
    fn filter_stack_roundtrips_through_project_json_and_autosave_meta() {
        let mut doc = Document::new(16, 16).unwrap();
        doc.add_background("Background");
        let id = doc.add_layer("Filtered");
        doc.find_mut(id).unwrap().filter_stack = vec![
            crate::document::FilterRecipe {
                id: "gaussian".into(),
                amount: 4.0,
                enabled: true,
            },
            crate::document::FilterRecipe {
                id: "mosaic".into(),
                amount: 8.0,
                enabled: false,
            },
        ];

        let raw = serialize_project(&doc, "stack");
        assert_eq!(raw["layers"][1]["filterStack"].as_array().unwrap().len(), 2);
        let back = roundtrip(&doc);
        assert_eq!(back.doc.layers[1].filter_stack, doc.layers[1].filter_stack);

        // Autosave v2 carries metadata but no pixels; the stack survives.
        let meta = serialize_project_meta(&doc, "stack");
        let restored = deserialize_project(&meta).unwrap();
        assert_eq!(
            restored.doc.layers[1].filter_stack,
            doc.layers[1].filter_stack
        );

        // Empty stacks omit the key entirely (old transcripts stay identical).
        doc.find_mut(id).unwrap().filter_stack.clear();
        let clean = serialize_project(&doc, "clean");
        assert!(clean["layers"][1].get("filterStack").is_none());

        // Junk entries are dropped with a warning; amounts are clamped.
        let mut hostile = serialize_project(&doc, "hostile");
        hostile["layers"][1]["filterStack"] = json!([
            {"id": "does-not-exist", "amount": 3, "enabled": true},
            {"id": "solarize", "amount": 1e9, "enabled": true}
        ]);
        let loaded = deserialize_project(&hostile).unwrap();
        assert_eq!(loaded.doc.layers[1].filter_stack.len(), 1);
        assert_eq!(loaded.doc.layers[1].filter_stack[0].amount, 254.0);
        assert!(loaded.warnings.iter().any(|w| w.contains("filter")));
    }

    #[test]
    fn project_roundtrip_preserves_pixels_and_layer_properties() {
        let doc = sample_doc();
        let back = roundtrip(&doc);
        assert_eq!((back.doc.width, back.doc.height), (600, 600));
        assert_eq!(
            back.doc
                .layers
                .iter()
                .map(|l| l.name.as_str())
                .collect::<Vec<_>>(),
            ["Background", "Layer 1", "Layer 2"]
        );
        assert_eq!(back.doc.composite(), doc.composite());
        let l = &back.doc.layers[2];
        assert_eq!(l.opacity, 0.5);
        assert_eq!(l.blend_mode, "multiply");
        assert!(!l.visible);
        assert!(back.warnings.is_empty(), "{:?}", back.warnings);
    }

    #[test]
    fn empty_layer_roundtrips_with_no_tiles() {
        let mut doc = Document::new(300, 200).unwrap();
        doc.add_background("Background");
        doc.add_layer("Empty");
        let json = serialize_project(&doc, "x");
        assert_eq!(json["layers"][1]["tiles"].as_array().unwrap().len(), 0);
        let back = roundtrip(&doc);
        assert_eq!(back.doc.composite(), doc.composite());
    }

    #[test]
    fn foreign_or_malformed_files_are_refused() {
        for bad in [
            json!(null),
            json!({"format": "nope", "version": 1, "width": 10, "height": 10, "layers": []}),
            json!({"format": "guazzo-project", "version": 99, "width": 10, "height": 10, "layers": []}),
        ] {
            let err = deserialize_project(&bad).unwrap_err();
            assert!(err.contains("not a valid guazzo project"), "{err}");
        }
    }

    #[test]
    fn canvas_limits_are_enforced_before_allocation() {
        for (w, h) in [(20000, 10), (10, 20000), (16384, 16384)] {
            let err = deserialize_project(&json!({
                "format": "guazzo-project", "version": 1, "width": w, "height": h, "layers": []
            }))
            .unwrap_err();
            assert!(err.contains("too large"), "{err}");
        }
        let ok = deserialize_project(&json!({
            "format": "guazzo-project", "version": 1, "width": 16384, "height": 400, "layers": []
        }))
        .unwrap();
        assert_eq!(ok.doc.width, 16384);
    }

    #[test]
    fn junk_tiles_are_skipped_and_reported() {
        let doc = sample_doc();
        let mut raw = serialize_project(&doc, "junk");
        raw["layers"][1]["tiles"]
            .as_array_mut()
            .unwrap()
            .push(json!({"tx": 999, "ty": 999, "data": "AAAA"}));
        raw["layers"][1]["tiles"]
            .as_array_mut()
            .unwrap()
            .push(json!({"tx": 0, "ty": 0, "data": "zzz-not-base64"}));
        let loaded = deserialize_project(&raw).unwrap();
        assert_eq!(loaded.doc.composite(), doc.composite());
        assert!(loaded
            .warnings
            .iter()
            .any(|w| w.contains("could not be restored")));
    }

    #[test]
    fn text_recipe_roundtrips_and_legacy_segs_load_as_one_line() {
        let mut doc = Document::new(300, 200).unwrap();
        let id = doc.add_layer("Text: hi");
        let layer = doc.find_mut(id).unwrap();
        layer.text_data = Some(json!({
            "lines": [
                [{"text": "hi", "bold": true, "italic": false, "underline": false, "strike": false, "font": "Georgia"}],
                [
                    {"text": "there", "bold": false, "italic": true, "underline": false, "strike": false, "font": "Arial"},
                    {"text": "!", "bold": false, "italic": false, "underline": true, "strike": false, "font": "Arial"}
                ]
            ],
            "x": 10, "y": 10, "w": 40, "h": 16, "size": 48, "color": [255, 0, 0]
        }));
        let back = roundtrip(&doc);
        let meta = back.doc.layers[0].text_data.as_ref().unwrap();
        assert_eq!(meta["lines"].as_array().unwrap().len(), 2);
        assert_eq!(meta["size"], 48.0);
        assert_eq!(meta["color"], json!([255.0, 0.0, 0.0]));

        let mut legacy = serialize_project(&doc, "legacy");
        legacy["layers"][0]["text"] = json!({
            "segs": [{"text": "old", "bold": false, "italic": false, "underline": false, "strike": false, "font": "Arial"}],
            "x": 1, "y": 2, "w": 30, "h": 12, "size": 24, "color": [1, 2, 3]
        });
        let loaded = deserialize_project(&legacy).unwrap();
        let meta = loaded.doc.layers[0].text_data.as_ref().unwrap();
        assert_eq!(meta["lines"].as_array().unwrap().len(), 1);
        assert_eq!(meta["lines"][0][0]["text"], "old");
    }

    #[test]
    fn junk_text_recipe_is_dropped_not_fatal() {
        let mut doc = Document::new(8, 8).unwrap();
        doc.add_layer("T");
        let mut raw = serialize_project(&doc, "junk-text");
        raw["layers"][0]["text"] = json!({"lines": "junk", "x": "no"});
        let loaded = deserialize_project(&raw).unwrap();
        assert!(loaded.doc.layers[0].text_data.is_none());
        assert_eq!(loaded.doc.composite(), doc.composite());
    }

    #[test]
    fn mask_roundtrips_byte_for_byte() {
        let mut doc = Document::new(20, 20).unwrap();
        doc.add_background("bg");
        let top = doc.add_layer("top");
        doc.find_mut(top)
            .unwrap()
            .grid
            .fill_rect(0, 0, 20, 20, [255, 0, 0, 255]);
        let mask = doc.attach_mask(top).unwrap();
        mask.fill_rect(0, 0, 10, 20, [255, 0, 0, 255]);
        let back = roundtrip(&doc);
        let m = back.doc.layers[1].mask.as_ref().unwrap();
        assert_eq!(mask_at(Some(m), 2, 2, 255), 0);
        assert_eq!(mask_at(Some(m), 15, 2, 255), 255);
        assert_eq!(back.doc.composite(), doc.composite());
    }

    #[test]
    fn adjustment_and_fill_layers_roundtrip_with_recipes() {
        let mut doc = Document::new(24, 24).unwrap();
        doc.add_background("");
        let adj = doc.add_adjust_layer(json!({
            "kind": "levels",
            "levels": {"inBlack": 10, "inWhite": 240, "gamma": 1.2, "outBlack": 5, "outWhite": 250}
        }));
        doc.find_mut(adj).unwrap().opacity = 0.75;
        let fill = doc.add_fill_layer([12, 34, 56], "Solid Colour", None, None);
        doc.find_mut(fill).unwrap().blend_mode = "screen".into();
        doc.find_mut(fill).unwrap().clip_to_below = Some(true);
        let back = roundtrip(&doc);
        assert_eq!(back.doc.layers.len(), 3);
        assert_eq!(back.doc.layers[1].kind, crate::document::LayerKind::Adjust);
        assert_eq!(
            back.doc.layers[1].adjust.as_ref().unwrap()["kind"],
            "levels"
        );
        assert_eq!(back.doc.layers[1].opacity, 0.75);
        assert_eq!(back.doc.layers[2].kind, crate::document::LayerKind::Fill);
        assert_eq!(
            back.doc.layers[2].fill.as_ref().unwrap().color,
            [12, 34, 56]
        );
        assert_eq!(back.doc.layers[2].blend_mode, "screen");
        assert_eq!(back.doc.layers[2].clip_to_below, Some(true));
        assert_eq!(back.doc.composite(), doc.composite());
    }

    #[test]
    fn gradient_fill_layer_roundtrips() {
        let mut doc = Document::new(16, 16).unwrap();
        doc.add_fill_layer(
            [10, 20, 30],
            "Grad",
            Some(json!({
                "type": "radial", "angle": 45,
                "stops": [{"at": 0.2, "color": [255, 0, 0]}, {"at": 0.9, "color": [0, 0, 255]}]
            })),
            None,
        );
        let back = roundtrip(&doc);
        let layer = &back.doc.layers[0];
        let g = layer.fill.as_ref().unwrap().gradient.as_ref().unwrap();
        assert_eq!(g.stops.len(), 2);
        assert_eq!(g.stops[0].at, 0.2);
        assert_eq!(g.stops[1].color, [0, 0, 255]);
        assert_eq!(back.doc.composite(), doc.composite());
    }

    #[test]
    fn flat_group_ids_survive_and_junk_is_dropped() {
        let mut doc = Document::new(64, 64).unwrap();
        let a = doc.add_layer("A");
        let b = doc.add_layer("B");
        doc.find_mut(a).unwrap().group_id = Some("G2".into());
        doc.find_mut(b).unwrap().group_id = Some("G2".into());
        doc.find_mut(b).unwrap().clip_to_below = Some(true);
        let back = roundtrip(&doc);
        assert_eq!(back.doc.layers[0].group_id.as_deref(), Some("G2"));
        assert_eq!(back.doc.layers[1].clip_to_below, Some(true));

        let mut raw = serialize_project(&doc, "junk-group");
        raw["layers"][0]["group"] = json!(42);
        raw["layers"][1]["group"] = json!("x".repeat(40));
        let back = deserialize_project(&raw).unwrap();
        assert!(back.doc.layers[0].group_id.is_none());
        assert!(back.doc.layers[1].group_id.is_none());
    }

    #[test]
    fn text_wrap_and_box_height_roundtrip_and_junk_wrap_is_dropped() {
        let mut doc = Document::new(64, 64).unwrap();
        let l = doc.add_layer("Text");
        doc.find_mut(l).unwrap().text_data = Some(json!({
            "lines": [[{"text": "hello world", "bold": false, "italic": false, "underline": false, "strike": false, "font": "Arial"}]],
            "x": 4, "y": 6, "w": 90, "h": 14, "wrap": 220, "boxH": 90,
            "size": 12, "color": [255, 255, 255]
        }));
        let back = roundtrip(&doc);
        let meta = back.doc.layers[0].text_data.as_ref().unwrap();
        assert_eq!(meta["wrap"], 220.0);
        assert_eq!(meta["boxH"], 90.0);

        let mut raw = serialize_project(&doc, "junk-wrap");
        raw["layers"][0]["text"]["wrap"] = json!("wide");
        let loaded = deserialize_project(&raw).unwrap();
        let meta = loaded.doc.layers[0].text_data.as_ref().unwrap();
        assert!(meta.get("wrap").is_none());
        assert_eq!(meta["boxH"], 90.0);
    }

    #[test]
    fn absurd_layer_count_is_refused() {
        let mut doc = Document::new(8, 8).unwrap();
        doc.add_layer("only");
        let mut raw = serialize_project(&doc, "many");
        raw["layers"] = Value::Array(
            (0..2500)
                .map(|_| json!({"name": "x", "tiles": []}))
                .collect(),
        );
        let err = deserialize_project(&raw).unwrap_err();
        assert!(err.contains("limit is 2000"), "{err}");
    }

    #[test]
    fn clean_project_loads_without_warnings_but_repairs_are_reported() {
        let mut doc = Document::new(64, 64).unwrap();
        doc.add_layer("Broken");
        let raw = json!({
            "format": "guazzo-project", "version": 1, "width": 64, "height": 64,
            "layers": [{
                "name": "Broken", "opacity": 4, "blendMode": "not-a-mode",
                "tiles": [
                    {"tx": 0, "ty": 0, "data": "AAAA"},
                    {"tx": -1, "ty": 0, "data": "AAAA"}
                ]
            }]
        });
        let loaded = deserialize_project(&raw).unwrap();
        let joined = loaded.warnings.join(" | ");
        assert!(joined.contains("opacity 4 is not 0–1"), "{joined}");
        assert!(
            joined.contains("unknown blend mode \"not-a-mode\""),
            "{joined}"
        );
        assert!(joined.contains("2 tiles could not be restored"), "{joined}");
    }

    #[test]
    fn hostile_tile_lists_are_refused_before_allocating() {
        let mut doc = Document::new(64, 64).unwrap();
        doc.add_layer("L");
        let mut raw = serialize_project(&doc, "bomb");
        raw["layers"][0]["tiles"] = Value::Array(
            (0..5000)
                .map(|_| json!({"tx": 0, "ty": 0, "data": ""}))
                .collect(),
        );
        let err = deserialize_project(&raw).unwrap_err();
        assert!(err.contains("the limit is 4096"), "{err}");

        let mut raw = serialize_project(&doc, "budget");
        raw["layers"][0]["tiles"] = Value::Array(
            (0..1200)
                .map(|i| json!({"tx": i % 60, "ty": i / 60, "data": ""}))
                .collect(),
        );
        let err = deserialize_project(&raw).unwrap_err();
        assert!(err.contains("needs more than 512 tiles"), "{err}");
    }

    #[test]
    fn budget_numbers_agree_and_refusal_names_the_ceiling() {
        assert!(project_byte_estimate(MAX_PROJECT_TILES) <= MAX_JSON_BYTES);
        #[allow(clippy::assertions_on_constants)]
        {
            assert!(MAX_PROJECT_TILES * TILE_BYTES <= crate::docmeta::MAX_IMPORT_BYTES);
        }
        assert!(project_tile_refusal(1, 0).is_none());
        assert!(project_tile_refusal(MAX_PROJECT_TILES, 0).is_none());
        let msg = project_tile_refusal(MAX_PROJECT_TILES + 1, 0).unwrap();
        assert!(msg.contains("saves up to 512"), "{msg}");
    }

    #[test]
    fn smart_source_counts_toward_the_save_budget() {
        let mut doc = Document::new(64, 64).unwrap();
        let id = doc.add_layer("Smart");
        doc.find_mut(id).unwrap().smart = Some(SmartSource {
            width: 5000,
            height: 4000,
            data: vec![0; 4],
        });
        let smart = project_smart_bytes(&doc);
        assert!(smart > 100 * 1024 * 1024, "got {smart}");
        let refusal = project_tile_refusal(320, smart).unwrap();
        assert!(refusal.contains("MB"), "{refusal}");
    }

    #[test]
    fn text_size_is_clamped_to_the_rasteriser_limit() {
        let mut doc = Document::new(8, 8).unwrap();
        let id = doc.add_layer("T");
        doc.find_mut(id).unwrap().text_data = Some(json!({
            "lines": [[{"text": "hi", "bold": false, "italic": false, "underline": false, "strike": false, "font": "Inter"}]],
            "x": 0, "y": 0, "w": 8, "h": 8, "size": 1e9, "color": [255, 255, 255]
        }));
        let back = roundtrip(&doc);
        assert_eq!(
            back.doc.layers[0].text_data.as_ref().unwrap()["size"],
            1000.0
        );
    }

    #[test]
    fn fractional_tile_coordinates_are_reported() {
        let mut doc = Document::new(600, 600).unwrap();
        let id = doc.add_layer("L");
        doc.find_mut(id)
            .unwrap()
            .grid
            .fill_rect(10, 10, 20, 20, [1, 2, 3, 255]);
        let mut raw = serialize_project(&doc, "probe");
        raw["layers"][0]["tiles"][0]["tx"] = json!(0.5);
        let loaded = deserialize_project(&raw).unwrap();
        assert!(loaded
            .warnings
            .iter()
            .any(|w| w.contains("could not be restored")));
    }
}
