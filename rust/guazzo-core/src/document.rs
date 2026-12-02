//! Document and layer tree: the native port of `src/engine/document.ts`.
//!
//! Layers are a bottom-to-top stack of pixel, adjustment, fill and group
//! nodes. `composite_rect` walks the stack; a group composites its subtree
//! into a scratch buffer and then blends the result as one source.
//!
//! Layer styles (`effects`) are carried on the layer and rendered through the
//! effects pipeline when present.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use crate::adjust::{adjust_label, compile_adjust};
use crate::blend::composite_pixel_f64;
use crate::effects::{effect_padding, render_layer_effects, LayerEffects, EFFECT_MAX_PIXELS};
use crate::effects_bake::RgbaBuffer;
use crate::fillgradient::{fill_gradient_colour_at, normalize_fill_gradient, FillGradientSpec};
use crate::fillpattern::{fill_pattern_colour_at, normalize_fill_pattern, FillPattern};
use crate::filter_stack::apply_filter_stack;
use crate::full_transform::SmartPlacement;
use crate::jsmath::to_u8_clamped;
use crate::mask::Rect;
use crate::smart::SmartSource;
use crate::tile::{BadDimensions, TileGrid, TileRect};
use crate::TILE;

pub type LayerId = u64;

static NEXT_LAYER_ID: AtomicU64 = AtomicU64::new(1);
static WARNED_STYLE_SKIP: AtomicBool = AtomicBool::new(false);

fn next_id() -> LayerId {
    NEXT_LAYER_ID.fetch_add(1, Ordering::Relaxed)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LayerKind {
    Pixel,
    Adjust,
    Fill,
    Group,
}

#[derive(Debug, Clone)]
pub struct Fill {
    pub color: [u8; 3],
    pub gradient: Option<FillGradientSpec>,
    pub pattern: Option<FillPattern>,
}

/// One non-destructive filter step. `id` uses the native app's `FilterOp::id`
/// names; the amount is clamped to the shared range and no selection rect is
/// stored, so preview and bake always use the full grid.
#[derive(Debug, Clone, PartialEq)]
pub struct FilterRecipe {
    pub id: String,
    pub amount: f64,
    pub enabled: bool,
}

#[derive(Debug, Clone)]
pub struct Layer {
    pub id: LayerId,
    pub name: String,
    pub kind: LayerKind,
    pub grid: TileGrid,
    pub visible: bool,
    pub opacity: f64,
    pub blend_mode: String,
    pub locked: bool,
    pub text_data: Option<serde_json::Value>,
    pub group_id: Option<String>,
    pub pass_through: Option<bool>,
    pub children: Vec<Layer>,
    pub mask: Option<TileGrid>,
    pub clip_to_below: Option<bool>,
    pub effects: Option<LayerEffects>,
    pub mask_hide: Option<bool>,
    pub adjust: Option<serde_json::Value>,
    pub fill: Option<Fill>,
    pub smart: Option<SmartSource>,
    /// Non-destructive placement transform for smart objects. `None` keeps
    /// existing project transcripts byte-identical (the field is omitted).
    pub smart_placement: Option<SmartPlacement>,
    /// Non-destructive filters applied to a temporary grid clone before
    /// layer effects and pixel blending. Empty keeps old transcripts intact.
    pub filter_stack: Vec<FilterRecipe>,
    pub vector_paths: Option<serde_json::Value>,
}

/// Composite one straight-alpha pixel into `out`, rounding like a
/// `Uint8ClampedArray` store.
fn blend_into(out: &mut [u8], dp: usize, mode: &str, src: [f64; 4], x: i64, y: i64) {
    let dst = [
        out[dp] as f64,
        out[dp + 1] as f64,
        out[dp + 2] as f64,
        out[dp + 3] as f64,
    ];
    // TS composites normal layers with overNormal(): direct 0..255 arithmetic.
    // The normalized W3C formula is algebraically equal but rounds differently
    // (e.g. 50 % red over white gave 227 here and 228 in TS). Mirror the exact
    // operation order so project composites stay byte-identical.
    if mode == "normal" {
        let [sr, sg, sb, sa] = src;
        let [dr, dg, db, da] = dst;
        let as_ = sa / 255.0;
        let ab = da / 255.0;
        let ao = as_ + ab * (1.0 - as_);
        if ao == 0.0 {
            out[dp] = 0;
            out[dp + 1] = 0;
            out[dp + 2] = 0;
            out[dp + 3] = 0;
            return;
        }
        let w_s = (1.0 - as_) * ab;
        out[dp] = to_u8_clamped((as_ * sr + w_s * dr) / ao);
        out[dp + 1] = to_u8_clamped((as_ * sg + w_s * dg) / ao);
        out[dp + 2] = to_u8_clamped((as_ * sb + w_s * db) / ao);
        out[dp + 3] = to_u8_clamped(ao * 255.0);
        return;
    }
    let mut res = [0.0f64; 4];
    composite_pixel_f64(mode, src, dst, &mut res, x as f64, y as f64);
    for i in 0..4 {
        out[dp + i] = to_u8_clamped(res[i]);
    }
}

impl Layer {
    fn new(
        id: LayerId,
        name: &str,
        kind: LayerKind,
        width: i64,
        height: i64,
    ) -> Result<Self, BadDimensions> {
        Ok(Self {
            id,
            name: name.to_string(),
            kind,
            grid: TileGrid::new(width, height)?,
            visible: true,
            opacity: 1.0,
            blend_mode: "normal".into(),
            locked: false,
            text_data: None,
            group_id: None,
            pass_through: None,
            children: Vec::new(),
            mask: None,
            clip_to_below: None,
            effects: None,
            mask_hide: None,
            adjust: None,
            fill: None,
            smart: None,
            smart_placement: None,
            filter_stack: Vec::new(),
            vector_paths: None,
        })
    }
}

fn cloned_layer(src: &Layer) -> Layer {
    let id = next_id();
    let mut copy = src.clone();
    copy.id = id;
    copy.children = src.children.iter().map(cloned_layer).collect();
    copy
}

/// Deep-copy a layer's metadata, pixels, mask, recipes and subtree into an
/// already-created destination layer, giving every copied node a fresh id.
pub fn clone_layer_contents(
    doc: &mut Document,
    src_id: LayerId,
    dst_id: LayerId,
) -> Result<(), String> {
    let src = doc
        .find(src_id)
        .ok_or_else(|| "cloneLayer: source layer is missing".to_string())?
        .clone();
    let name = doc
        .find(dst_id)
        .ok_or_else(|| "cloneLayer: destination layer is missing".to_string())?
        .name
        .clone();
    let mut copy = cloned_layer(&src);
    copy.id = dst_id;
    copy.name = name;
    *doc.find_mut(dst_id).expect("checked above") = copy;
    Ok(())
}

/// The 27 blend modes a layer may use (paint-only `behind`/`clear` excluded).
pub const LAYER_BLEND_MODES: [&str; 27] = [
    "normal",
    "dissolve",
    "darken",
    "multiply",
    "color-burn",
    "linear-burn",
    "darker-color",
    "lighten",
    "screen",
    "color-dodge",
    "linear-dodge",
    "lighter-color",
    "overlay",
    "soft-light",
    "hard-light",
    "vivid-light",
    "linear-light",
    "pin-light",
    "hard-mix",
    "difference",
    "exclusion",
    "subtract",
    "divide",
    "hue",
    "saturation",
    "color",
    "luminosity",
];

fn is_layer_mode(mode: &str) -> bool {
    mode != "behind" && LAYER_BLEND_MODES.contains(&mode)
}

/// Write mask coverage; masks store inverse coverage in RGB and alpha 255.
pub fn set_mask_at(mask: &mut TileGrid, x: i64, y: i64, value: u8) {
    let tx = x.div_euclid(TILE as i64);
    let ty = y.div_euclid(TILE as i64);
    if let Some(tile) = mask.tile(tx, ty, true) {
        let i =
            ((((y - ty * TILE as i64) as usize) * TILE) + ((x - tx * TILE as i64) as usize)) * 4;
        let inv = 255u8.wrapping_sub(value);
        tile.data[i] = inv;
        tile.data[i + 1] = inv;
        tile.data[i + 2] = inv;
        tile.data[i + 3] = 255;
        tile.version += 1;
    }
}

/// Paint a soft dab into mask coverage, mirroring TypeScript paintMaskDab.
/// Masks store inverse coverage in RGB with alpha 255.
#[allow(clippy::too_many_arguments)] // mirrors TypeScript paintMaskDab
pub fn paint_mask_dab(
    mask: &mut TileGrid,
    x: f64,
    y: f64,
    radius: f64,
    hardness: f64,
    alpha: f64,
    value: u8,
    empty: u8,
) -> Option<(i64, i64, i64, i64)> {
    let r = radius.max(0.5);
    let x0 = (x - r).floor() as i64;
    let y0 = (y - r).floor() as i64;
    let x1 = (x + r).ceil() as i64;
    let y1 = (y + r).ceil() as i64;
    let x0 = x0.max(0);
    let y0 = y0.max(0);
    let x1 = x1.min(mask.width() as i64);
    let y1 = y1.min(mask.height() as i64);
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    let hard = hardness.clamp(0.0, 0.999);
    let inner = r * hard;
    let mut touched = false;
    let txa = x0.div_euclid(TILE as i64);
    let txa_end = (x1 - 1).div_euclid(TILE as i64);
    let tya = y0.div_euclid(TILE as i64);
    let tya_end = (y1 - 1).div_euclid(TILE as i64);
    for ty in tya..=tya_end {
        for tx in txa..=txa_end {
            let bx = tx * TILE as i64;
            let by = ty * TILE as i64;
            let existing = mask.tile(tx, ty, false).is_some();
            if !existing && value == empty {
                continue;
            }
            let Some(tile) = mask.tile(tx, ty, true) else {
                continue;
            };
            if !existing {
                let hidden = 255u8.wrapping_sub(empty);
                for p in (0..tile.data.len()).step_by(4) {
                    tile.data[p] = hidden;
                    tile.data[p + 1] = hidden;
                    tile.data[p + 2] = hidden;
                    tile.data[p + 3] = 255;
                }
            }
            let cx = (x0.max(bx) - bx) as usize;
            let cy = (y0.max(by) - by) as usize;
            let cw = (x1.min(bx + TILE as i64) - bx) as usize - cx;
            let ch = (y1.min(by + TILE as i64) - by) as usize - cy;
            let mut wrote = false;
            for yy in 0..ch {
                for xx in 0..cw {
                    let gx = bx + cx as i64 + xx as i64;
                    let gy = by + cy as i64 + yy as i64;
                    let dx = gx as f64 + 0.5 - x;
                    let dy = gy as f64 + 0.5 - y;
                    let dist = dx.hypot(dy);
                    if dist > r {
                        continue;
                    }
                    let mut wgt = 1.0;
                    if dist > inner {
                        let t = (dist - inner) / (r - inner).max(1e-6);
                        wgt = 1.0 - t * t * (3.0 - 2.0 * t);
                    }
                    let k = wgt * alpha;
                    if k <= 0.0 {
                        continue;
                    }
                    let i = ((cy + yy) * TILE + cx + xx) * 4;
                    let cur = 255u8.wrapping_sub(tile.data[i]) as f64;
                    let next = cur + (value as f64 - cur) * k;
                    let hidden = 255u8.wrapping_sub(next.clamp(0.0, 255.0).round() as u8);
                    tile.data[i] = hidden;
                    tile.data[i + 1] = hidden;
                    tile.data[i + 2] = hidden;
                    tile.data[i + 3] = 255;
                    wrote = true;
                }
            }
            if wrote {
                touched = true;
                tile.version += 1;
            }
        }
    }
    touched.then_some((x0, y0, x1 - x0, y1 - y0))
}

pub fn fill_mask_from_selection(
    mask: &mut TileGrid,
    sel: &crate::mask::SelectionMask,
    hide_outside: bool,
    prior_default: u8,
) {
    if let Some(b) = sel.bbox() {
        let bx0 = b.x.max(0);
        let by0 = b.y.max(0);
        let bx1 = (b.x + b.w).min(mask.width() as i64);
        let by1 = (b.y + b.h).min(mask.height() as i64);
        if bx1 <= bx0 || by1 <= by0 {
            return;
        }
        for ty in by0.div_euclid(crate::TILE as i64)..=((by1 - 1).div_euclid(crate::TILE as i64)) {
            for tx in
                bx0.div_euclid(crate::TILE as i64)..=((bx1 - 1).div_euclid(crate::TILE as i64))
            {
                for yy in 0..crate::TILE as i64 {
                    for xx in 0..crate::TILE as i64 {
                        let gx = tx * crate::TILE as i64 + xx;
                        let gy = ty * crate::TILE as i64 + yy;
                        if gx < 0
                            || gy < 0
                            || gx >= mask.width() as i64
                            || gy >= mask.height() as i64
                        {
                            continue;
                        }
                        let inside = gx >= bx0 && gy >= by0 && gx < bx1 && gy < by1;
                        if inside {
                            let prior = mask_at(Some(&*mask), gx, gy, prior_default);
                            let a = crate::mask::PixelMask::alpha_at(sel, gx, gy);
                            set_mask_at(mask, gx, gy, prior.min(a));
                        } else if hide_outside {
                            set_mask_at(mask, gx, gy, 0);
                        }
                    }
                }
            }
        }
    }
}

pub fn mask_at(mask: Option<&TileGrid>, x: i64, y: i64, default: u8) -> u8 {
    match mask {
        None => default,
        // Masks store inverse coverage in the red channel (255 = fully hidden).
        Some(grid) => grid.pixel(x, y).map(|p| 255 - p[0]).unwrap_or(default),
    }
}

#[derive(Clone)]
pub struct Document {
    pub width: i64,
    pub height: i64,
    /// bottom → top
    pub layers: Vec<Layer>,
    pub revision: u64,
    /// Session selection. Not serialized into project files; history entries
    /// swap it so selection changes are undoable alongside pixel edits.
    pub selection: Option<crate::mask::SelectionMask>,
}

impl Document {
    /// Multiply a layer pixels by its mask and drop the mask (Apply Layer Mask).
    pub fn bake_layer_mask(&mut self, id: LayerId) -> Result<(), String> {
        let (w, h) = (self.width, self.height);
        let layer = self
            .find_mut(id)
            .ok_or_else(|| "bakeLayerMask: no such layer".to_string())?;
        let Some(mask) = layer.mask.clone() else {
            return Ok(());
        };
        let default = if layer.mask_hide.unwrap_or(false) {
            0u8
        } else {
            255u8
        };
        layer
            .grid
            .for_each_tile_in_rect(0, 0, w, h, false, |tile, rect: TileRect| {
                let TileRect {
                    cx,
                    cy,
                    cw,
                    ch,
                    bx,
                    by,
                } = rect;
                for yy in 0..ch {
                    for xx in 0..cw {
                        let gx = bx + cx as i64 + xx as i64;
                        let gy = by + cy as i64 + yy as i64;
                        let m = mask_at(Some(&mask), gx, gy, default) as f64 / 255.0;
                        if m >= 1.0 {
                            continue;
                        }
                        let i = ((cy + yy) * TILE + cx + xx) * 4;
                        tile.data[i + 3] = (tile.data[i + 3] as f64 * m) as u8;
                    }
                }
                tile.version += 1;
            });
        layer.mask = None;
        layer.mask_hide = Some(false);
        Ok(())
    }
    pub fn new(width: i64, height: i64) -> Result<Self, BadDimensions> {
        // Validate eagerly through a throwaway grid, as the TS constructor does.
        TileGrid::new(width, height)?;
        Ok(Self {
            width,
            height,
            layers: Vec::new(),
            revision: 0,
            selection: None,
        })
    }

    pub fn add_layer(&mut self, name: &str) -> LayerId {
        let id = next_id();
        let mut layer = Layer::new(id, name, LayerKind::Pixel, self.width, self.height)
            .expect("document dimensions were validated in new");
        layer.name = if name.is_empty() {
            format!("Layer {id}")
        } else {
            name.to_string()
        };
        self.layers.push(layer);
        id
    }

    pub fn add_background(&mut self, name: &str) -> LayerId {
        let id = self.add_layer(name);
        let (w, h) = (self.width, self.height);
        if let Some(layer) = self.find_mut(id) {
            layer.grid.fill_rect(0, 0, w, h, [255, 255, 255, 255]);
        }
        id
    }

    pub fn add_adjust_layer(&mut self, spec: serde_json::Value) -> LayerId {
        let id = next_id();
        let label = adjust_label(
            spec.get("kind")
                .and_then(serde_json::Value::as_str)
                .unwrap_or(""),
        );
        let mut layer = Layer::new(id, label, LayerKind::Adjust, self.width, self.height)
            .expect("document dimensions were validated in new");
        layer.adjust = Some(spec);
        self.layers.push(layer);
        id
    }

    pub fn add_fill_layer(
        &mut self,
        color: [u8; 3],
        name: &str,
        gradient: Option<serde_json::Value>,
        pattern: Option<serde_json::Value>,
    ) -> LayerId {
        let id = next_id();
        let mut layer = Layer::new(id, name, LayerKind::Fill, self.width, self.height)
            .expect("document dimensions were validated in new");
        layer.fill = Some(Fill {
            color,
            gradient: gradient
                .as_ref()
                .map(|g| normalize_fill_gradient(Some(g)))
                .filter(|_| pattern.is_none()),
            pattern: pattern.as_ref().map(|p| normalize_fill_pattern(Some(p))),
        });
        self.layers.push(layer);
        id
    }

    pub fn add_group(&mut self, name: &str) -> LayerId {
        let id = self.add_layer(name);
        if let Some(layer) = self.find_mut(id) {
            layer.kind = LayerKind::Group;
            layer.children = Vec::new();
        }
        id
    }

    pub fn add_layer_to(&mut self, parent: LayerId, name: &str) -> Result<LayerId, String> {
        if self.find(parent).map(|l| l.kind) != Some(LayerKind::Group) {
            return Err("addLayerTo: parent is not a group".into());
        }
        let id = next_id();
        let layer = Layer::new(id, name, LayerKind::Pixel, self.width, self.height)
            .map_err(|e| e.to_string())?;
        let parent = self.find_mut(parent).expect("checked above");
        parent.children.push(layer);
        Ok(id)
    }

    pub fn add_group_to(&mut self, parent: LayerId, name: &str) -> Result<LayerId, String> {
        if self.find(parent).map(|l| l.kind) != Some(LayerKind::Group) {
            return Err("addGroupTo: parent is not a group".into());
        }
        let id = next_id();
        let mut layer = Layer::new(id, name, LayerKind::Group, self.width, self.height)
            .map_err(|e| e.to_string())?;
        layer.children = Vec::new();
        let parent = self.find_mut(parent).expect("checked above");
        parent.children.push(layer);
        Ok(id)
    }

    pub fn find(&self, id: LayerId) -> Option<&Layer> {
        fn walk(list: &[Layer], id: LayerId) -> Option<&Layer> {
            for layer in list {
                if layer.id == id {
                    return Some(layer);
                }
                if let Some(hit) = walk(&layer.children, id) {
                    return Some(hit);
                }
            }
            None
        }
        walk(&self.layers, id)
    }

    pub fn find_mut(&mut self, id: LayerId) -> Option<&mut Layer> {
        fn walk(list: &mut [Layer], id: LayerId) -> Option<&mut Layer> {
            for layer in list {
                if layer.id == id {
                    return Some(layer);
                }
                if let Some(hit) = walk(&mut layer.children, id) {
                    return Some(hit);
                }
            }
            None
        }
        walk(&mut self.layers, id)
    }

    /// Ids of the direct children of `parent` (top level when `None`), bottom-first.
    /// Insert an empty group directly above `ref_id` in the same parent.
    pub fn new_group_above(&mut self, ref_id: LayerId, name: &str) -> Result<LayerId, String> {
        let parent = self
            .parent_of(ref_id)
            .ok_or_else(|| "newGroupAbove: reference layer is missing".to_string())?;
        let at = match parent {
            None => self.layers.iter().position(|l| l.id == ref_id),
            Some(p) => self
                .find(p)
                .and_then(|g| g.children.iter().position(|l| l.id == ref_id)),
        }
        .ok_or_else(|| "newGroupAbove: reference layer is missing".to_string())?;
        let id = self.add_group(if name.is_empty() { "Group" } else { name });
        let group = self
            .remove_layer(id)
            .ok_or_else(|| "newGroupAbove: group lost".to_string())?;
        self.insert_layer(parent, group, (at + 1) as i64)?;
        Ok(id)
    }

    /// Wrap `id` in a new group in place, returning the group id.
    pub fn group_layer(&mut self, id: LayerId, name: &str) -> Result<LayerId, String> {
        let parent = self
            .parent_of(id)
            .ok_or_else(|| "groupLayer: the layer is not in the document".to_string())?;
        let index = match parent {
            None => self.layers.iter().position(|l| l.id == id),
            Some(p) => self
                .find(p)
                .and_then(|g| g.children.iter().position(|l| l.id == id)),
        }
        .ok_or_else(|| "groupLayer: the layer is not in the document".to_string())?;
        let layer = self
            .remove_layer_from(parent, id)
            .ok_or_else(|| "groupLayer: the layer is not in the document".to_string())?;
        let group_id = self.add_group(if name.is_empty() { "Group" } else { name });
        let group = self
            .remove_layer(group_id)
            .ok_or_else(|| "groupLayer: group lost".to_string())?;
        self.insert_layer(parent, group, index as i64)?;
        self.insert_layer(Some(group_id), layer, 0)?;
        Ok(group_id)
    }

    /// Replace a group by its children in the same parent, returning the new
    /// active id (first child, parent, or last remaining layer).
    pub fn ungroup(&mut self, id: LayerId) -> Result<LayerId, String> {
        let group = self
            .find(id)
            .ok_or_else(|| "ungroup: the layer is not in the document".to_string())?;
        if group.kind != LayerKind::Group {
            return Err("ungroup: select a group first".to_string());
        }
        let parent = self
            .parent_of(id)
            .ok_or_else(|| "ungroup: the layer is not in the document".to_string())?;
        let index = match parent {
            None => self.layers.iter().position(|l| l.id == id),
            Some(p) => self
                .find(p)
                .and_then(|g| g.children.iter().position(|l| l.id == id)),
        }
        .ok_or_else(|| "ungroup: the layer is not in the document".to_string())?;
        let children = self.layer_ids_in(Some(id));
        for (i, child) in children.iter().enumerate() {
            let layer = self
                .remove_layer_from(Some(id), *child)
                .ok_or_else(|| "ungroup: child lost".to_string())?;
            self.insert_layer(parent, layer, (index + i) as i64)?;
        }
        self.remove_layer_from(parent, id);
        let fallback = children
            .first()
            .copied()
            .or(parent)
            .or_else(|| self.all_layers().last().copied())
            .ok_or_else(|| "ungroup: no layer left".to_string())?;
        Ok(fallback)
    }

    /// Show or hide a layer.
    pub fn set_layer_visible(&mut self, id: LayerId, visible: bool) -> Result<(), String> {
        let layer = self
            .find_mut(id)
            .ok_or_else(|| "setLayerVisible: the layer is not in the document".to_string())?;
        layer.visible = visible;
        Ok(())
    }

    /// Rename a layer.
    pub fn set_layer_name(&mut self, id: LayerId, name: &str) -> Result<(), String> {
        let layer = self
            .find_mut(id)
            .ok_or_else(|| "setLayerName: the layer is not in the document".to_string())?;
        layer.name = name.to_string();
        Ok(())
    }

    /// Lock or unlock a layer against edits.
    pub fn set_layer_locked(&mut self, id: LayerId, locked: bool) -> Result<(), String> {
        let layer = self
            .find_mut(id)
            .ok_or_else(|| "setLayerLocked: the layer is not in the document".to_string())?;
        layer.locked = locked;
        Ok(())
    }

    /// Set a layer's blend mode; only the modes the compositor accepts.
    pub fn set_layer_blend(&mut self, id: LayerId, mode: &str) -> Result<(), String> {
        if !LAYER_BLEND_MODES.contains(&mode) {
            return Err(format!("setLayerBlend: unknown blend mode \"{mode}\""));
        }
        let layer = self
            .find_mut(id)
            .ok_or_else(|| "setLayerBlend: the layer is not in the document".to_string())?;
        layer.blend_mode = mode.to_string();
        Ok(())
    }

    /// Delete a layer (or subtree) and return the layer that should become
    /// active: the next sibling, else the previous sibling, else the parent.
    pub fn delete_layer(&mut self, id: LayerId) -> Result<LayerId, String> {
        if self.layer_count() <= 1 {
            return Err("Delete Layer: a document keeps at least one layer".to_string());
        }
        let parent = self
            .parent_of(id)
            .ok_or_else(|| "Delete Layer: the layer is not in the document".to_string())?;
        let index = match parent {
            None => self.layers.iter().position(|l| l.id == id),
            Some(p) => self
                .find(p)
                .and_then(|g| g.children.iter().position(|l| l.id == id)),
        }
        .ok_or_else(|| "Delete Layer: the layer is not in the document".to_string())?;
        self.remove_layer_from(parent, id)
            .ok_or_else(|| "Delete Layer: the layer is not in the document".to_string())?;
        let list_len = match parent {
            None => self.layers.len(),
            Some(p) => self.find(p).map(|g| g.children.len()).unwrap_or(0),
        };
        if let Some(p) = parent {
            if list_len == 0 {
                return Ok(p);
            }
        }
        let next_index = index.min(list_len.saturating_sub(1));
        let next = match parent {
            None => self.layers.get(next_index).map(|l| l.id),
            Some(p) => self
                .find(p)
                .and_then(|g| g.children.get(next_index))
                .map(|l| l.id),
        };
        next.or(parent)
            .ok_or_else(|| "Delete Layer: no layer left to select".to_string())
    }

    /// Add a fresh pixel layer directly above `ref_id` (inside the same group
    /// when the reference is a group child), returning its id.
    pub fn add_layer_above(&mut self, ref_id: LayerId, name: &str) -> Result<LayerId, String> {
        let parent = self
            .parent_of(ref_id)
            .ok_or_else(|| "addLayerAbove: reference layer is missing".to_string())?;
        let at = match parent {
            None => self.layers.iter().position(|l| l.id == ref_id),
            Some(p) => self
                .find(p)
                .and_then(|g| g.children.iter().position(|l| l.id == ref_id)),
        }
        .ok_or_else(|| "addLayerAbove: reference layer is missing".to_string())?;
        let created = self.add_layer(if name.is_empty() { "Layer" } else { name });
        let layer = self
            .remove_layer(created)
            .ok_or_else(|| "addLayerAbove: layer lost".to_string())?;
        self.insert_layer(parent, layer, (at + 1) as i64)?;
        Ok(created)
    }

    /// Duplicate a layer (or subtree) directly above its source, returning the
    /// new id. Uses `cloned_layer`, so pixels, masks, styles, smart sources and
    /// text recipes travel with the copy.
    pub fn duplicate_layer(&mut self, id: LayerId) -> Result<LayerId, String> {
        let parent = self
            .parent_of(id)
            .ok_or_else(|| "duplicateLayer: layer is missing".to_string())?;
        let at = match parent {
            None => self.layers.iter().position(|l| l.id == id),
            Some(p) => self
                .find(p)
                .and_then(|g| g.children.iter().position(|l| l.id == id)),
        }
        .ok_or_else(|| "duplicateLayer: layer is missing".to_string())?;
        let src = self
            .find(id)
            .ok_or_else(|| "duplicateLayer: layer is missing".to_string())?
            .clone();
        // Keep the source name: the original browser engine's Duplicate Layer
        // clones the layer metadata (including `name`) without renaming it, so
        // appending " copy" here would diverge from the recorded project JSON
        // (ADR-011 whole-app recording).
        let copy = cloned_layer(&src);
        let new_id = copy.id;
        self.insert_layer(parent, copy, (at + 1) as i64)?;
        Ok(new_id)
    }

    pub fn layer_ids_in(&self, parent: Option<LayerId>) -> Vec<LayerId> {
        match parent {
            None => self.layers.iter().map(|l| l.id).collect(),
            Some(p) => self
                .find(p)
                .map(|l| l.children.iter().map(|c| c.id).collect())
                .unwrap_or_default(),
        }
    }

    pub fn parent_of(&self, id: LayerId) -> Option<Option<LayerId>> {
        fn walk(list: &[Layer], id: LayerId, parent: Option<LayerId>) -> Option<Option<LayerId>> {
            for layer in list {
                if layer.id == id {
                    return Some(parent);
                }
                if let Some(hit) = walk(&layer.children, id, Some(layer.id)) {
                    return Some(hit);
                }
            }
            None
        }
        walk(&self.layers, id, None)
    }

    pub fn in_document(&self, id: LayerId) -> bool {
        self.find(id).is_some()
    }

    pub fn insert_layer(
        &mut self,
        parent: Option<LayerId>,
        mut layer: Layer,
        index: i64,
    ) -> Result<(), String> {
        if self.in_document(layer.id) {
            return Err(format!(
                "insertLayer: \"{}\" is already in the document - detach it with removeLayerFrom before inserting",
                layer.name
            ));
        }
        if let Some(parent_id) = parent {
            if parent_id == layer.id || self.within(layer.id, parent_id) {
                return Err(format!(
                    "insertLayer: cannot insert \"{}\" into its own descendant",
                    layer.name
                ));
            }
            let parent = self
                .find_mut(parent_id)
                .ok_or_else(|| "insertLayer: parent is not in the document".to_string())?;
            let at = index.clamp(0, parent.children.len() as i64) as usize;
            // Keep the layer's id stable while moving ownership into the tree.
            layer.id = layer.id.max(1);
            parent.children.insert(at, layer);
        } else {
            let at = index.clamp(0, self.layers.len() as i64) as usize;
            self.layers.insert(at, layer);
        }
        Ok(())
    }

    fn within(&self, ancestor: LayerId, node: LayerId) -> bool {
        if ancestor == node {
            return true;
        }
        let Some(a) = self.find(ancestor) else {
            return false;
        };
        a.children.iter().any(|kid| self.within(kid.id, node))
    }

    pub fn remove_layer(&mut self, id: LayerId) -> Option<Layer> {
        fn walk(list: &mut Vec<Layer>, id: LayerId) -> Option<Layer> {
            if let Some(at) = list.iter().position(|l| l.id == id) {
                return Some(list.remove(at));
            }
            for layer in list.iter_mut() {
                if let Some(hit) = walk(&mut layer.children, id) {
                    return Some(hit);
                }
            }
            None
        }
        walk(&mut self.layers, id)
    }

    /// Merge a top-level pixel layer into the pixel layer directly below it.
    ///
    /// The merge is a pixel operation, not a flattened composite: both layers
    /// must be ordinary raster pixels and the lower layer must not contribute
    /// mask, opacity, blend mode or clipping. Every refusal is stated instead
    /// of silently baking the wrong pixels.
    pub fn merge_down(&mut self, upper_id: LayerId) -> Result<LayerId, String> {
        let ids = self.layer_ids_in(None);
        let Some(index) = ids.iter().position(|&id| id == upper_id) else {
            return Err(
                "Merge Down works on top-level layers — move this layer out of its group first."
                    .into(),
            );
        };
        if index == 0 {
            return Err("Merge Down needs a layer below".into());
        }
        let below_id = ids[index - 1];
        let (upper, below) = (
            self.find(upper_id)
                .ok_or_else(|| "Merge Down: layer is no longer in the document".to_string())?,
            self.find(below_id).ok_or_else(|| {
                "Merge Down: layer below is no longer in the document".to_string()
            })?,
        );
        if upper.kind != LayerKind::Pixel || below.kind != LayerKind::Pixel {
            return Err("Merge Down needs two pixel layers".into());
        }
        if upper.effects.is_some() || below.effects.is_some() {
            return Err("Merge Down does not carry layer styles — flatten first".into());
        }
        if upper.clip_to_below == Some(true) || below.clip_to_below == Some(true) {
            return Err("Merge Down cannot merge a clipped layer — flatten first".into());
        }
        if !upper.visible {
            return Err("Merge Down would bake a hidden layer — show it first".into());
        }
        if !below.visible {
            return Err("Merge Down would composite onto a hidden layer".into());
        }
        if upper.smart.is_some() || below.smart.is_some() {
            return Err("Merge Down does not flatten smart objects — rasterise them first".into());
        }
        if upper.text_data.is_some() || below.text_data.is_some() {
            return Err(
                "Merge Down would break a live type recipe — rasterise the type first".into(),
            );
        }
        if !upper.filter_stack.is_empty() || !below.filter_stack.is_empty() {
            return Err("Merge Down does not bake filter stacks — bake filters first".into());
        }
        if below.mask.is_some() || below.opacity < 1.0 || below.blend_mode != "normal" {
            return Err(
                "Merge Down applies the lower layer's mask, opacity and blend — flatten first"
                    .into(),
            );
        }
        let lower_bbox = crate::transform::grid_bbox(&below.grid)
            .ok_or_else(|| "Merge Down found nothing to merge".to_string())?;
        let upper_bbox = crate::transform::grid_bbox(&upper.grid);
        let bb = union_merge_rects(Some(lower_bbox), upper_bbox)
            .and_then(|rect| clip_merge_rect(rect, self.width, self.height))
            .ok_or_else(|| "Merge Down found nothing to merge".to_string())?;
        let n = (bb.w * bb.h * 4) as usize;
        let mut lower_px = vec![0u8; n];
        let mut upper_px = vec![0u8; n];
        below
            .grid
            .read_rect(bb.x, bb.y, bb.w, bb.h, &mut lower_px)
            .map_err(|_| "Merge Down could not read the layer pixels".to_string())?;
        upper
            .grid
            .read_rect(bb.x, bb.y, bb.w, bb.h, &mut upper_px)
            .map_err(|_| "Merge Down could not read the layer pixels".to_string())?;
        let mode = upper.blend_mode.clone();
        let opacity = upper.opacity;
        let mask = upper.mask.clone();
        let hide = upper.mask_hide == Some(true);
        for row in 0..bb.h {
            for col in 0..bb.w {
                let i = ((row * bb.w + col) * 4) as usize;
                let x = bb.x + col;
                let y = bb.y + row;
                let cover = mask
                    .as_ref()
                    .map(|grid| mask_at(Some(grid), x, y, if hide { 0 } else { 255 }))
                    .unwrap_or(255) as f64
                    / 255.0;
                let sa = upper_px[i + 3] as f64 * opacity * cover;
                if sa <= 0.0 {
                    continue;
                }
                let src = [
                    upper_px[i] as f64,
                    upper_px[i + 1] as f64,
                    upper_px[i + 2] as f64,
                    sa,
                ];
                let dst = [
                    lower_px[i] as f64,
                    lower_px[i + 1] as f64,
                    lower_px[i + 2] as f64,
                    lower_px[i + 3] as f64,
                ];
                let mut out = [0.0f64; 4];
                composite_pixel_f64(&mode, src, dst, &mut out, x as f64, y as f64);
                lower_px[i] = to_u8_clamped(out[0]);
                lower_px[i + 1] = to_u8_clamped(out[1]);
                lower_px[i + 2] = to_u8_clamped(out[2]);
                lower_px[i + 3] = to_u8_clamped(out[3]);
            }
        }
        let below = self
            .find_mut(below_id)
            .ok_or_else(|| "Merge Down: layer below is no longer in the document".to_string())?;
        below
            .grid
            .write_rect(bb.x, bb.y, bb.w, bb.h, &lower_px)
            .map_err(|_| "Merge Down could not write the layer pixels".to_string())?;
        self.remove_layer(upper_id);
        Ok(below_id)
    }

    pub fn remove_layer_from(&mut self, parent: Option<LayerId>, id: LayerId) -> Option<Layer> {
        match parent {
            None => self.remove_layer(id),
            Some(parent_id) => {
                let parent = self.find_mut(parent_id)?;
                let at = parent.children.iter().position(|l| l.id == id)?;
                Some(parent.children.remove(at))
            }
        }
    }

    /// The only move primitive; handles parent changes and the forward-shift
    /// off-by-one in one place.
    /// Move a layer up/down among its own siblings (`delta` 1 = towards the
    /// top of the document list, -1 = towards the bottom).
    pub fn move_layer_relative(&mut self, id: LayerId, delta: i64) -> Result<(), String> {
        let parent = self
            .parent_of(id)
            .ok_or_else(|| "moveLayer: layer is not in the document".to_string())?;
        let list_len = match parent {
            None => self.layers.len(),
            Some(p) => self.find(p).map(|l| l.children.len()).unwrap_or(0),
        };
        let index = match parent {
            None => self.layers.iter().position(|l| l.id == id),
            Some(p) => self
                .find(p)
                .and_then(|l| l.children.iter().position(|c| c.id == id)),
        }
        .ok_or_else(|| "moveLayer: source index does not match the tree".to_string())?
            as i64;
        let target = (index + delta).clamp(0, list_len as i64 - 1);
        if target == index {
            return Ok(());
        }
        // `move_layer_to` takes the PRE-removal splice index: removing the
        // layer first shifts every later slot down by one.
        let at = if target > index { target + 1 } else { target };
        self.move_layer_to(parent, id, index, parent, at)
    }

    pub fn move_layer_to(
        &mut self,
        from_parent: Option<LayerId>,
        id: LayerId,
        from_index: i64,
        to_parent: Option<LayerId>,
        to_index: i64,
    ) -> Result<(), String> {
        if let Some(parent_id) = to_parent {
            if self.within(id, parent_id) {
                return Err("moveLayer: cannot move a group into its own descendant".into());
            }
        }
        let actual_parent = self
            .parent_of(id)
            .ok_or_else(|| "moveLayer: layer is not in the document".to_string())?;
        if actual_parent != from_parent {
            return Err("moveLayer: source index does not match the tree".into());
        }
        let list_len = match from_parent {
            None => self.layers.len(),
            Some(p) => self.find(p).map(|l| l.children.len()).unwrap_or(0),
        };
        if from_index < 0 || from_index >= list_len as i64 {
            return Err("moveLayer: source index does not match the tree".into());
        }
        let layer = self
            .remove_layer_from(from_parent, id)
            .ok_or_else(|| "moveLayer: source index does not match the tree".to_string())?;
        let mut at = to_index;
        if from_parent == to_parent && from_index < to_index {
            at -= 1;
        }
        let target_len = match to_parent {
            None => self.layers.len(),
            Some(p) => self.find(p).map(|l| l.children.len()).unwrap_or(0),
        } as i64;
        let at = at.clamp(0, target_len) as usize;
        match to_parent {
            None => self.layers.insert(at, layer),
            Some(p) => {
                let parent = self.find_mut(p).ok_or_else(|| {
                    "moveLayer: destination parent is not in the document".to_string()
                })?;
                parent.children.insert(at, layer);
            }
        }
        Ok(())
    }

    pub fn all_layers(&self) -> Vec<LayerId> {
        fn walk(list: &[Layer], out: &mut Vec<LayerId>) {
            for layer in list {
                out.push(layer.id);
                walk(&layer.children, out);
            }
        }
        let mut out = Vec::new();
        walk(&self.layers, &mut out);
        out
    }

    pub fn layer_count(&self) -> usize {
        self.all_layers().len()
    }

    pub fn layer_number(&self, id: LayerId) -> Option<usize> {
        self.all_layers().iter().position(|l| *l == id)
    }

    pub fn attach_mask(&mut self, id: LayerId) -> Option<&mut TileGrid> {
        let (w, h) = (self.width, self.height);
        let layer = self.find_mut(id)?;
        if layer.mask.is_none() {
            layer.mask = TileGrid::new(w, h).ok();
        }
        layer.mask.as_mut()
    }

    /// Composite a doc-space rect into straight RGBA (w*h*4).
    pub fn composite_rect(&self, x: i64, y: i64, w: i64, h: i64) -> Result<Vec<u8>, String> {
        let need = usize::try_from(w)
            .ok()
            .and_then(|w| usize::try_from(h).ok().map(|h| w * h * 4))
            .ok_or_else(|| "compositeRect: bad rect".to_string())?;
        let mut out = vec![0u8; need];
        self.composite_layers(&self.layers, x, y, w, h, &mut out);
        Ok(out)
    }

    pub fn composite(&self) -> Result<Vec<u8>, String> {
        self.composite_rect(0, 0, self.width, self.height)
    }

    fn group_content_rect(&self, list: &[Layer], x: i64, y: i64, w: i64, h: i64) -> Option<Rect> {
        let mut x0 = i64::MAX;
        let mut y0 = i64::MAX;
        let mut x1 = i64::MIN;
        let mut y1 = i64::MIN;
        fn visit(layers: &[Layer], bounds: &mut [i64; 4]) -> bool {
            for l in layers {
                if !l.visible || l.opacity <= 0.0 {
                    continue;
                }
                if l.kind == LayerKind::Adjust || l.kind == LayerKind::Fill {
                    return false;
                }
                if l.kind == LayerKind::Group {
                    if !visit(&l.children, bounds) {
                        return false;
                    }
                    continue;
                }
                let pad = l
                    .effects
                    .as_ref()
                    .map(|fx| effect_padding(fx) as i64 + 2)
                    .unwrap_or(0);
                let mut any = false;
                l.grid.for_each_tile_ref(|_t, tx, ty| {
                    any = true;
                    let ax = tx * TILE as i64 - pad;
                    let ay = ty * TILE as i64 - pad;
                    let bx = (tx + 1) * TILE as i64 + pad;
                    let by = (ty + 1) * TILE as i64 + pad;
                    bounds[0] = bounds[0].min(ax);
                    bounds[1] = bounds[1].min(ay);
                    bounds[2] = bounds[2].max(bx);
                    bounds[3] = bounds[3].max(by);
                });
                let _ = any;
            }
            true
        }
        let mut bounds = [x0, y0, x1, y1];
        if !visit(list, &mut bounds) {
            return None;
        }
        [x0, y0, x1, y1] = bounds;
        if x0 > x1 {
            return Some(Rect {
                x: 0,
                y: 0,
                w: 0,
                h: 0,
            });
        }
        let cx = x.max(x0);
        let cy = y.max(y0);
        let cw = (x + w).min(x1) - cx;
        let ch = (y + h).min(y1) - cy;
        if cw <= 0 || ch <= 0 {
            return Some(Rect {
                x: 0,
                y: 0,
                w: 0,
                h: 0,
            });
        }
        Some(Rect {
            x: cx,
            y: cy,
            w: cw,
            h: ch,
        })
    }

    pub fn composite_layers(&self, list: &[Layer], x: i64, y: i64, w: i64, h: i64, out: &mut [u8]) {
        for layer in list {
            if !layer.visible || layer.opacity <= 0.0 {
                continue;
            }
            let op = layer.opacity;
            let mode = if is_layer_mode(&layer.blend_mode) {
                layer.blend_mode.as_str()
            } else {
                "normal"
            };

            if layer.kind == LayerKind::Group
                && layer.pass_through == Some(true)
                && layer.opacity >= 1.0
                && layer.mask.is_none()
                && layer.clip_to_below != Some(true)
                && layer.blend_mode == "normal"
            {
                self.composite_layers(&layer.children, x, y, w, h, out);
                continue;
            }

            if layer.kind == LayerKind::Group {
                if layer.children.is_empty() {
                    continue;
                }
                let rect = self.group_content_rect(&layer.children, x, y, w, h);
                if let Some(r) = rect {
                    if r.w == 0 || r.h == 0 {
                        continue;
                    }
                }
                let (gx0, gy0, gw, gh) = rect.map(|r| (r.x, r.y, r.w, r.h)).unwrap_or((x, y, w, h));
                let mut src = vec![0u8; (gw * gh * 4) as usize];
                self.composite_layers(&layer.children, gx0, gy0, gw, gh, &mut src);
                let default_mask = if layer.mask_hide == Some(true) {
                    0
                } else {
                    255
                };
                for yy in 0..gh {
                    let gy = gy0 + yy;
                    if gy < 0 || gy >= self.height {
                        continue;
                    }
                    for xx in 0..gw {
                        let gx = gx0 + xx;
                        if gx < 0 || gx >= self.width {
                            continue;
                        }
                        let sp = ((yy * gw + xx) * 4) as usize;
                        let dpi = (gy - y) * w + (gx - x);
                        if dpi < 0 || dpi >= w * h {
                            continue;
                        }
                        let mut sa = src[sp + 3] as f64
                            * op
                            * (mask_at(layer.mask.as_ref(), gx, gy, default_mask) as f64 / 255.0);
                        if sa <= 0.0 {
                            continue;
                        }
                        let dp = (dpi * 4) as usize;
                        let da = out[dp + 3];
                        if layer.clip_to_below == Some(true) {
                            sa *= da as f64 / 255.0;
                        }
                        if sa <= 0.0 {
                            continue;
                        }
                        let _ = da;
                        blend_into(
                            out,
                            dp,
                            mode,
                            [src[sp] as f64, src[sp + 1] as f64, src[sp + 2] as f64, sa],
                            gx,
                            gy,
                        );
                    }
                }
                continue;
            }

            if layer.kind == LayerKind::Adjust {
                let spec = layer
                    .adjust
                    .clone()
                    .unwrap_or_else(|| serde_json::json!({"kind": "levels"}));
                let adj = compile_adjust(&spec);
                let default_mask = if layer.mask_hide == Some(true) {
                    0
                } else {
                    255
                };
                for yy in 0..h {
                    let gy = y + yy;
                    if gy < 0 || gy >= self.height {
                        continue;
                    }
                    for xx in 0..w {
                        let gx = x + xx;
                        if gx < 0 || gx >= self.width {
                            continue;
                        }
                        let dp = ((yy * w + xx) * 4) as usize;
                        let a = out[dp + 3];
                        if a == 0 {
                            continue;
                        }
                        let (r0, g0, b0) = (out[dp], out[dp + 1], out[dp + 2]);
                        let [nr, ng, nb] = adj.apply(r0 as f64, g0 as f64, b0 as f64);
                        let mut m = (mask_at(layer.mask.as_ref(), gx, gy, default_mask) as f64
                            / 255.0)
                            * op;
                        if layer.clip_to_below == Some(true) {
                            m *= a as f64 / 255.0;
                        }
                        if m <= 0.0 {
                            continue;
                        }
                        if mode != "normal" {
                            let a0 = a;
                            blend_into(
                                out,
                                dp,
                                mode,
                                [nr as f64, ng as f64, nb as f64, 255.0 * m],
                                gx,
                                gy,
                            );
                            out[dp + 3] = a0;
                        } else if m >= 1.0 {
                            out[dp] = nr;
                            out[dp + 1] = ng;
                            out[dp + 2] = nb;
                        } else {
                            out[dp] = to_u8_clamped(r0 as f64 + (nr as f64 - r0 as f64) * m);
                            out[dp + 1] = to_u8_clamped(g0 as f64 + (ng as f64 - g0 as f64) * m);
                            out[dp + 2] = to_u8_clamped(b0 as f64 + (nb as f64 - b0 as f64) * m);
                        }
                    }
                }
                continue;
            }

            if layer.kind == LayerKind::Fill {
                let Some(fill) = &layer.fill else {
                    continue;
                };
                let default_mask = if layer.mask_hide == Some(true) {
                    0
                } else {
                    255
                };
                for yy in 0..h {
                    let gy = y + yy;
                    if gy < 0 || gy >= self.height {
                        continue;
                    }
                    for xx in 0..w {
                        let gx = x + xx;
                        if gx < 0 || gx >= self.width {
                            continue;
                        }
                        let col: [u8; 3] = match (&fill.pattern, &fill.gradient) {
                            (Some(p), _) => fill_pattern_colour_at(p, gx, gy),
                            (None, Some(g)) => fill_gradient_colour_at(
                                g,
                                gx as f64,
                                gy as f64,
                                self.width as f64,
                                self.height as f64,
                            ),
                            _ => fill.color,
                        };
                        let mut sa = 255.0
                            * op
                            * (mask_at(layer.mask.as_ref(), gx, gy, default_mask) as f64 / 255.0);
                        if sa <= 0.0 {
                            continue;
                        }
                        let dp = ((yy * w + xx) * 4) as usize;
                        if layer.clip_to_below == Some(true) {
                            sa *= out[dp + 3] as f64 / 255.0;
                        }
                        if sa <= 0.0 {
                            continue;
                        }
                        blend_into(
                            out,
                            dp,
                            mode,
                            [col[0] as f64, col[1] as f64, col[2] as f64, sa],
                            gx,
                            gy,
                        );
                    }
                }
                continue;
            }

            let default_mask = if layer.mask_hide == Some(true) {
                0
            } else {
                255
            };

            // Non-destructive filters run on a temporary full-grid clone so
            // the stored pixels are never mutated. Both the style pass and the
            // raw pixel pass below read this filtered grid, so preview and a
            // destructive bake share the exact same core stack function.
            let mut filtered = None;
            if !layer.filter_stack.is_empty() {
                let mut grid = layer.grid.clone();
                if apply_filter_stack(&mut grid, &layer.filter_stack).is_ok() {
                    filtered = Some(grid);
                }
            }
            let source_grid = filtered.as_ref().unwrap_or(&layer.grid);

            // Layer styles render over a padded rect around the layer's
            // pixels: a shadow can reach outside the layer, so the region is
            // expanded by the style's reach and the overlap is blended.
            if let Some(fx) = layer.effects.as_ref() {
                let pad = effect_padding(fx) as i64 + 2;
                let rx = 0.max(x - pad);
                let ry = 0.max(y - pad);
                let rw = (self.width).min(x + w + pad) - rx;
                let rh = (self.height).min(y + h + pad) - ry;
                if rw <= 0 || rh <= 0 {
                    continue;
                }
                if rw * rh > EFFECT_MAX_PIXELS {
                    // Skip the style, keep the pixels. Warn once per process.
                    if !WARNED_STYLE_SKIP.swap(true, Ordering::Relaxed) {
                        eprintln!(
                            "layer styles are skipped above {EFFECT_MAX_PIXELS} px of styled content"
                        );
                    }
                } else {
                    let mut data = vec![0u8; (rw * rh * 4) as usize];
                    let _ = source_grid.read_rect(rx, ry, rw, rh, &mut data);
                    let content = RgbaBuffer::from_data(data, rw as usize, rh as usize);
                    if let Ok(styled) = render_layer_effects(content, fx) {
                        for yy in 0..h {
                            let gy = y + yy;
                            if gy < 0 || gy >= self.height || gy < ry || gy >= ry + rh {
                                continue;
                            }
                            for xx in 0..w {
                                let gx = x + xx;
                                if gx < 0 || gx >= self.width || gx < rx || gx >= rx + rw {
                                    continue;
                                }
                                let sp = (((gy - ry) * rw + (gx - rx)) * 4) as usize;
                                let mut sa = styled.data[sp + 3] as f64;
                                if sa == 0.0 {
                                    continue;
                                }
                                if op < 1.0 {
                                    sa *= op;
                                }
                                if layer.mask.is_some() {
                                    sa *= mask_at(layer.mask.as_ref(), gx, gy, default_mask) as f64
                                        / 255.0;
                                }
                                if sa == 0.0 {
                                    continue;
                                }
                                let dp = ((yy * w + xx) * 4) as usize;
                                if layer.clip_to_below == Some(true) {
                                    sa *= out[dp + 3] as f64 / 255.0;
                                    if sa == 0.0 {
                                        continue;
                                    }
                                }
                                blend_into(
                                    out,
                                    dp,
                                    mode,
                                    [
                                        styled.data[sp] as f64,
                                        styled.data[sp + 1] as f64,
                                        styled.data[sp + 2] as f64,
                                        sa,
                                    ],
                                    gx,
                                    gy,
                                );
                            }
                        }
                        continue;
                    }
                }
            }

            source_grid.for_each_tile_in_rect_ref(x, y, w, h, |tile, r| {
                for yy in 0..r.ch {
                    let gy = r.by + r.cy as i64 + yy as i64;
                    for xx in 0..r.cw {
                        let gx = r.bx + r.cx as i64 + xx as i64;
                        let p = ((r.cy + yy) * TILE + (r.cx + xx)) * 4;
                        let sa0 = tile.data[p + 3];
                        if sa0 == 0 {
                            continue;
                        }
                        let mut sa = sa0 as f64
                            * op
                            * (mask_at(layer.mask.as_ref(), gx, gy, default_mask) as f64 / 255.0);
                        if sa <= 0.0 {
                            continue;
                        }
                        let dpi = (gy - y) * w + (gx - x);
                        if dpi < 0 || dpi >= w * h {
                            continue;
                        }
                        let dp = (dpi * 4) as usize;
                        let da = out[dp + 3];
                        if layer.clip_to_below == Some(true) {
                            sa *= da as f64 / 255.0;
                            if sa <= 0.0 {
                                continue;
                            }
                        }
                        let _ = da;
                        blend_into(
                            out,
                            dp,
                            mode,
                            [
                                tile.data[p] as f64,
                                tile.data[p + 1] as f64,
                                tile.data[p + 2] as f64,
                                sa,
                            ],
                            gx,
                            gy,
                        );
                    }
                }
            });
        }
    }
}

fn union_merge_rects(a: Option<Rect>, b: Option<Rect>) -> Option<Rect> {
    match (a, b) {
        (Some(a), Some(b)) => {
            let x = a.x.min(b.x);
            let y = a.y.min(b.y);
            let right = (a.x + a.w).max(b.x + b.w);
            let bottom = (a.y + a.h).max(b.y + b.h);
            Some(Rect {
                x,
                y,
                w: right - x,
                h: bottom - y,
            })
        }
        (Some(rect), None) | (None, Some(rect)) => Some(rect),
        (None, None) => None,
    }
}

fn clip_merge_rect(rect: Rect, width: i64, height: i64) -> Option<Rect> {
    let x0 = rect.x.max(0);
    let y0 = rect.y.max(0);
    let x1 = (rect.x + rect.w).min(width);
    let y1 = (rect.y + rect.h).min(height);
    (x1 > x0 && y1 > y0).then_some(Rect {
        x: x0,
        y: y0,
        w: x1 - x0,
        h: y1 - y0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effects::normalize_layer_effects;

    fn doc() -> Document {
        Document::new(8, 6).unwrap()
    }

    #[test]
    fn filter_stack_preview_does_not_mutate_stored_pixels_and_matches_bake_byte_for_byte() {
        let mut d = Document::new(32, 32).unwrap();
        d.add_background("Background");
        let id = d.add_layer("Filtered");
        d.find_mut(id)
            .unwrap()
            .grid
            .fill_rect(4, 4, 24, 24, [200, 30, 40, 255]);
        let stack = vec![
            FilterRecipe {
                id: "solarize".into(),
                amount: 128.0,
                enabled: true,
            },
            FilterRecipe {
                id: "mosaic".into(),
                amount: 8.0,
                enabled: true,
            },
        ];
        d.find_mut(id).unwrap().filter_stack = stack.clone();
        let before = d.find(id).unwrap().grid.pixel(5, 5);
        let preview = d.composite().unwrap();
        // Preview is derived from a clone: the stored pixels must be untouched.
        assert_eq!(d.find(id).unwrap().grid.pixel(5, 5), before);
        // Simulate the app's Bake Filters: apply the same core stack in place.
        {
            let layer = d.find_mut(id).unwrap();
            crate::filter_stack::apply_filter_stack(&mut layer.grid, &stack).unwrap();
            layer.filter_stack.clear();
        }
        assert_eq!(d.composite().unwrap(), preview);
    }

    #[test]
    fn filter_stack_enable_reorder_and_remove_change_the_composite() {
        let mut d = Document::new(32, 32).unwrap();
        d.add_background("Background");
        let id = d.add_layer("Filtered");
        d.find_mut(id)
            .unwrap()
            .grid
            .fill_rect(0, 0, 16, 16, [240, 20, 30, 255]);
        d.find_mut(id)
            .unwrap()
            .grid
            .fill_rect(16, 16, 16, 16, [20, 80, 240, 255]);
        let solarize = FilterRecipe {
            id: "solarize".into(),
            amount: 128.0,
            enabled: true,
        };
        let mosaic = FilterRecipe {
            id: "gaussian".into(),
            amount: 4.0,
            enabled: true,
        };
        d.find_mut(id).unwrap().filter_stack = vec![solarize.clone(), mosaic.clone()];
        let both = d.composite().unwrap();
        d.find_mut(id).unwrap().filter_stack = vec![mosaic.clone(), solarize.clone()];
        let reordered = d.composite().unwrap();
        assert_ne!(both, reordered, "order must be observable");
        d.find_mut(id).unwrap().filter_stack = vec![
            solarize.clone(),
            FilterRecipe {
                enabled: false,
                ..mosaic.clone()
            },
        ];
        let disabled = d.composite().unwrap();
        assert_ne!(both, disabled, "enabling must be observable");
        d.find_mut(id).unwrap().filter_stack = vec![solarize.clone()];
        let removed = d.composite().unwrap();
        assert_ne!(both, removed, "removal must be observable");
        let _ = (disabled, removed);
    }

    #[test]
    fn clone_layer_deep_copies_pixels_mask_and_children() {
        let mut d = doc();
        let group = d.add_group("Group");
        let child = d.add_layer_to(group, "Child").unwrap();
        d.find_mut(child)
            .unwrap()
            .grid
            .write_rect(1, 1, 1, 1, &[9, 8, 7, 6])
            .unwrap();
        let mut mask = TileGrid::new(8, 6).unwrap();
        mask.fill_rect(0, 0, 8, 6, [255, 0, 0, 255]);
        d.find_mut(child).unwrap().mask = Some(mask);
        d.find_mut(child).unwrap().text_data = Some(serde_json::json!({"lines": [["hi"]]}));

        let copy = d.add_group("Group copy");
        clone_layer_contents(&mut d, group, copy).unwrap();

        let copied = d.find(copy).unwrap();
        let copied_child = copied.children.first().expect("child copied");
        assert_ne!(copied_child.id, child);
        assert_eq!(copied_child.grid.pixel(1, 1), Some([9, 8, 7, 6]));
        assert_eq!(
            copied_child.mask.as_ref().unwrap().pixel(0, 0),
            Some([255, 0, 0, 255])
        );
        assert_eq!(copied_child.text_data, d.find(child).unwrap().text_data);
    }

    #[test]
    fn add_and_order_layers_bottom_to_top() {
        let mut d = doc();
        let bottom = d.add_background("Background");
        let top = d.add_layer("Layer 2");
        assert_eq!(d.layers.len(), 2);
        assert_eq!(d.layers[0].id, bottom);
        assert_eq!(d.layers[1].id, top);
        assert_eq!(d.layer_count(), 2);
        assert_eq!(d.layer_number(bottom), Some(0));
        assert_eq!(d.parent_of(bottom), Some(None));
    }

    #[test]
    fn group_children_live_inside_the_group() {
        let mut d = doc();
        let group = d.add_group("Group");
        let child = d.add_layer_to(group, "Child").unwrap();
        assert_eq!(d.layers.len(), 1);
        assert_eq!(d.parent_of(child), Some(Some(group)));
        assert!(d.in_document(child));
        assert_eq!(d.layer_count(), 2);
        assert_eq!(d.all_layers(), vec![group, child]);
        assert!(d.add_layer_to(child, "Nope").is_err());
    }

    #[test]
    fn insert_rejects_duplicates_and_own_descendants() {
        let mut d = doc();
        let a = d.add_layer("A");
        let b = d.add_layer("B");
        let layer = d.remove_layer(b).unwrap();
        assert!(d.insert_layer(None, layer, 0).is_ok());
        let group = d.add_group("G");
        let child = d.add_layer_to(group, "C").unwrap();
        let child_layer = d.remove_layer(child).unwrap();
        assert!(d.insert_layer(Some(group), child_layer, 0).is_ok());
        // A group cannot be inserted into its own child.
        let g = d.find(group).unwrap();
        let g_layer = g.clone();
        assert!(d.insert_layer(Some(child), g_layer, 0).is_err());
        let _ = a;
    }

    #[test]
    fn move_forward_within_one_parent_keeps_order() {
        let mut d = doc();
        let a = d.add_layer("A");
        let b = d.add_layer("B");
        let c = d.add_layer("C");
        d.move_layer_to(None, a, 0, None, 3).unwrap();
        assert_eq!(
            d.layers.iter().map(|l| l.id).collect::<Vec<_>>(),
            vec![b, c, a]
        );
    }

    #[test]
    fn composite_opaque_background_is_white() {
        let mut d = doc();
        d.add_background("Background");
        let out = d.composite().unwrap();
        assert_eq!(out.len(), 8 * 6 * 4);
        for px in out.chunks_exact(4) {
            assert_eq!(px, [255, 255, 255, 255]);
        }
    }

    #[test]
    fn composite_pixel_layer_over_background() {
        let mut d = doc();
        d.add_background("Background");
        let top = d.add_layer("Red");
        d.find_mut(top)
            .unwrap()
            .grid
            .fill_rect(0, 0, 8, 6, [255, 0, 0, 255]);
        let out = d.composite().unwrap();
        assert_eq!(&out[0..4], &[255, 0, 0, 255]);
    }

    #[test]
    fn merge_down_composites_into_the_layer_below() {
        let mut d = doc();
        d.add_background("Background");
        let top = d.add_layer("Red");
        d.find_mut(top)
            .unwrap()
            .grid
            .fill_rect(0, 0, 4, 3, [255, 0, 0, 255]);
        let below = d.merge_down(top).unwrap();
        assert_eq!(d.layer_count(), 1);
        assert_eq!(d.layers[0].id, below);
        let out = d.composite().unwrap();
        assert_eq!(&out[0..4], &[255, 0, 0, 255]);
        assert_eq!(&out[(7 * 4)..(7 * 4 + 4)], &[255, 255, 255, 255]);
    }

    #[test]
    fn merge_down_refuses_a_bottom_layer_and_a_lower_mask() {
        let mut d = doc();
        let bottom = d.add_background("Background");
        assert_eq!(
            d.merge_down(bottom).unwrap_err(),
            "Merge Down needs a layer below"
        );
        let top = d.add_layer("Red");
        d.attach_mask(bottom).unwrap();
        assert_eq!(
            d.merge_down(top).unwrap_err(),
            "Merge Down applies the lower layer's mask, opacity and blend — flatten first"
        );
    }

    #[test]
    fn opacity_and_mask_fade_a_pixel_layer() {
        let mut d = doc();
        d.add_background("Background");
        let top = d.add_layer("Red");
        d.find_mut(top)
            .unwrap()
            .grid
            .fill_rect(0, 0, 8, 6, [255, 0, 0, 255]);
        d.find_mut(top).unwrap().opacity = 0.5;
        let out = d.composite().unwrap();
        // White backdrop, half red: 255, 127 (rounded ties-to-even would be 128?).
        assert!(out[0] == 255 && out[1] >= 126 && out[1] <= 128);
        d.find_mut(top).unwrap().opacity = 1.0;
        let mask = d.attach_mask(top).unwrap();
        // Mask tiles store inverse coverage in red: 255 hides.
        mask.fill_rect(0, 0, 4, 6, [255, 0, 0, 0]);
        let out = d.composite().unwrap();
        assert_eq!(&out[0..4], &[255, 255, 255, 255]);
        assert_eq!(&out[(7 * 4)..(7 * 4 + 4)], &[255, 0, 0, 255]);
    }

    #[test]
    fn adjust_layer_inverts_the_backdrop() {
        let mut d = doc();
        d.add_background("Background");
        let top = d.add_adjust_layer(serde_json::json!({"kind": "invert"}));
        assert_eq!(d.find(top).unwrap().kind, LayerKind::Adjust);
        let out = d.composite().unwrap();
        assert_eq!(&out[0..4], &[0, 0, 0, 255]);
    }

    #[test]
    fn fill_layer_paints_without_its_own_pixels() {
        let mut d = doc();
        let fill = d.add_fill_layer([0, 255, 0], "Green", None, None);
        assert_eq!(d.find(fill).unwrap().kind, LayerKind::Fill);
        let out = d.composite().unwrap();
        assert_eq!(&out[0..4], &[0, 255, 0, 255]);
    }

    #[test]
    fn group_opacity_applies_to_the_subtree_once() {
        let mut d = doc();
        d.add_background("Background");
        let group = d.add_group("Group");
        let red = d.add_layer_to(group, "Red").unwrap();
        d.find_mut(red)
            .unwrap()
            .grid
            .fill_rect(0, 0, 8, 6, [255, 0, 0, 255]);
        d.find_mut(group).unwrap().opacity = 0.5;
        let out = d.composite().unwrap();
        assert_eq!(&out[0..4], &[255, 128, 128, 255]);
    }

    #[test]
    fn composite_rect_clips_to_document() {
        let mut d = doc();
        d.add_background("Background");
        let out = d.composite_rect(-2, -2, 4, 4).unwrap();
        assert_eq!(out.len(), 4 * 4 * 4);
        // -2,-2 is outside the document: transparent, not white.
        assert_eq!(&out[0..4], &[0, 0, 0, 0]);
        assert_eq!(
            &out[(2 * 4 + 2) * 4..(2 * 4 + 2) * 4 + 4],
            &[255, 255, 255, 255]
        );
    }

    #[test]
    fn layer_styles_render_into_the_padded_rect() {
        let mut d = Document::new(12, 12).unwrap();
        let id = d.add_layer("Styled");
        let raw = serde_json::json!({
            "dropShadow": [{
                "enabled": true,
                "color": {"r": 0, "g": 0, "b": 0},
                "opacity": 1,
                "angle": 90,
                "distance": {"units": "Pixels", "value": 3},
                "size": {"units": "Pixels", "value": 2}
            }]
        });
        let fx = normalize_layer_effects(Some(&raw)).unwrap();
        {
            let layer = d.find_mut(id).unwrap();
            layer.effects = Some(fx);
            layer
                .grid
                .write_rect(4, 4, 4, 4, &[255u8, 0, 0, 255].repeat(16))
                .unwrap();
        }
        let out = d.composite().unwrap();
        assert_eq!(
            &out[((5 * 12) + 5) * 4..((5 * 12) + 5) * 4 + 4],
            &[255, 0, 0, 255]
        );
        let mut outside = 0;
        for y in 0..12 {
            for x in 0..12 {
                if (4..8).contains(&x) && (4..8).contains(&y) {
                    continue;
                }
                if out[((y * 12) + x) * 4 + 3] > 0 {
                    outside += 1;
                }
            }
        }
        assert!(
            outside > 0,
            "drop shadow must extend outside the layer content"
        );
    }

    #[test]
    fn duplicate_layer_inserts_above_the_source_and_copies_pixels() {
        let mut d = Document::new(8, 8).unwrap();
        let bg = d.add_layer("Background");
        let top = d.add_layer("Top");
        d.find_mut(top)
            .unwrap()
            .grid
            .write_rect(2, 2, 1, 1, &[1, 2, 3, 255])
            .unwrap();
        let copy = d.duplicate_layer(bg).unwrap();
        let ids = d.layer_ids_in(None);
        assert_eq!(ids, vec![bg, copy, top]);
        assert_eq!(
            d.find(top).unwrap().grid.pixel(2, 2).unwrap(),
            [1, 2, 3, 255]
        );
        assert_eq!(d.find(copy).unwrap().grid.pixel(2, 2), None);
        let copied = d.duplicate_layer(top).unwrap();
        assert_eq!(
            d.find(copied).unwrap().grid.pixel(2, 2).unwrap(),
            [1, 2, 3, 255]
        );
        assert_eq!(d.layer_ids_in(None), vec![bg, copy, top, copied]);
    }

    #[test]
    fn move_layer_relative_stays_inside_its_parent() {
        let mut d = Document::new(8, 8).unwrap();
        let a = d.add_layer("A");
        let b = d.add_layer("B");
        let c = d.add_layer("C");
        d.move_layer_relative(b, 1).unwrap();
        assert_eq!(d.layer_ids_in(None), vec![a, c, b]);
        d.move_layer_relative(b, -1).unwrap();
        assert_eq!(d.layer_ids_in(None), vec![a, b, c]);
        d.move_layer_relative(a, -1).unwrap();
        assert_eq!(d.layer_ids_in(None), vec![a, b, c]);
        d.move_layer_relative(c, 1).unwrap();
        assert_eq!(d.layer_ids_in(None), vec![a, b, c]);
    }

    #[test]
    fn add_layer_above_lands_in_the_reference_parent() {
        let mut d = Document::new(8, 8).unwrap();
        let bg = d.add_layer("Background");
        let top = d.add_layer("Top");
        let mid = d.add_layer_above(bg, "Mid").unwrap();
        assert_eq!(d.layer_ids_in(None), vec![bg, mid, top]);
        assert_eq!(d.find(mid).unwrap().grid.width(), 8);
        let group = d.add_group("Group");
        let child = d.add_layer_to(group, "Child").unwrap();
        let above = d.add_layer_above(child, "Above child").unwrap();
        assert_eq!(d.layer_ids_in(Some(group)), vec![child, above]);
        assert_eq!(d.parent_of(above), Some(Some(group)));
    }

    #[test]
    fn delete_layer_picks_the_neighbour_and_refuses_the_last() {
        let mut d = Document::new(4, 4).unwrap();
        let bg = d.add_layer("Background");
        let top = d.add_layer("Top");
        let mid = d.add_layer("Mid");
        assert_eq!(d.delete_layer(mid).unwrap(), top);
        assert_eq!(d.delete_layer(top).unwrap(), bg);
        assert!(d.delete_layer(bg).is_err());

        let group = d.add_group("Group");
        let child = d.add_layer_to(group, "Child").unwrap();
        assert_eq!(d.delete_layer(child).unwrap(), group);
    }

    #[test]
    fn layer_visibility_and_lock_are_settable() {
        let mut d = Document::new(4, 4).unwrap();
        let id = d.add_layer("Layer");
        d.set_layer_visible(id, false).unwrap();
        assert!(!d.find(id).unwrap().visible);
        d.set_layer_locked(id, true).unwrap();
        assert!(d.find(id).unwrap().locked);
        d.set_layer_blend(id, "multiply").unwrap();
        assert_eq!(d.find(id).unwrap().blend_mode, "multiply");
        assert!(d.set_layer_blend(id, "not-a-mode").is_err());
        assert!(d.set_layer_visible(9999, true).is_err());
    }

    #[test]
    fn group_authoring_wraps_and_unwraps_in_place() {
        let mut d = Document::new(4, 4).unwrap();
        let bg = d.add_layer("Background");
        let top = d.add_layer("Top");
        let empty = d.new_group_above(top, "Group 1").unwrap();
        assert_eq!(d.layer_ids_in(None), vec![bg, top, empty]);
        let wrapped = d.group_layer(top, "Group 2").unwrap();
        assert_eq!(d.layer_ids_in(None), vec![bg, wrapped, empty]);
        assert_eq!(d.layer_ids_in(Some(wrapped)), vec![top]);
        assert_eq!(d.ungroup(wrapped).unwrap(), top);
        assert_eq!(d.layer_ids_in(None), vec![bg, top, empty]);
        assert!(d.ungroup(top).is_err());
    }
}
