//! Rust port of `engine-scenario.ts`: the whole-app scenario oracle from
//! `scripts/engine-cli.mjs`. It runs the same document/layer/history operations
//! over `guazzo-core` and emits the same canonical, hash-checked transcript.

#![forbid(unsafe_code)]

use guazzo_core::adjust::{apply_adjust_to_grid, apply_simple_adjust_to_grid};
use guazzo_core::bgerase::{BgEraseOptions, background_erase_dab};
use guazzo_core::colourreplace::{ReplaceColourOptions, replace_colour_dab};
use guazzo_core::document::{
    Document, LayerId, fill_mask_from_selection, paint_mask_dab, set_mask_at,
};
use guazzo_core::effects::normalize_layer_effects;
use guazzo_core::fillpattern::normalize_fill_pattern;
use guazzo_core::filter::{FilterKind, FilterOptions as ClassicFilterOptions, apply_filter};
use guazzo_core::filters2::{
    CloudMode, F2Rect as FilterRect, MinMaxMode, PolarMode, RadialMode, SpherizeMode, box_blur,
    clouds, crystallize, dust_scratches, emboss, find_edges, high_pass, lens_flare, median_filter,
    min_max, motion_blur, offset_filter, oil_paint, polar_coordinates, radial_blur, ripple,
    solarize, spherize, trace_contour, twirl, wave,
};
use guazzo_core::flood::{
    FloodOptions, RegionOptions, Rgba, erase_region, flood_fill, magic_wand, sample_grid,
};
use guazzo_core::full_transform::{
    FullTransformSpec, WarpSpec, transform_layer_full,
    transform_selection as core_transform_selection,
};
use guazzo_core::gradient::{GradColor, GradientKind, GradientSpec, GradientStop, fill_gradient};
use guazzo_core::heal::{
    FillOptions as HealOptions, Rect4 as HealRect, content_aware_fill as core_content_aware_fill,
    spot_heal,
};
use guazzo_core::imageops::{flip, rotate90, rotate180, trim_document};
use guazzo_core::io::{base64_to_bytes, deserialize_project, serialize_project};
use guazzo_core::magnetic::{Pt as MagneticPt, snap_to_edges};
use guazzo_core::mask::{PixelMask, SelectionMask, clear_masked};
use guazzo_core::r#move::{apply_layer_move, snapshot_grid};
use guazzo_core::paint::{DabOptions, stamp_dab};
use guazzo_core::patch::patch_from_offset;
use guazzo_core::perspective::{Quad, perspective_crop};
use guazzo_core::plane::{FillColor, FillOptions, FillRect, fill_plane};
use guazzo_core::refine::{RefineOptions, refine_selection};
use guazzo_core::resize::{canvas_resize_document, crop_document, resize_document};
use guazzo_core::retouch::{
    CloneOptions, DodgeBurnMode, DodgeBurnOptions, FocusMode, FocusOptions, RedEyeOptions,
    RetouchDab, SmudgeOptions, SpongeMode, SpongeOptions, ToneRange, clone_dab, dodge_burn_dab,
    focus_dab, red_eye_dab, smudge_dab, sponge_dab,
};
use guazzo_core::selectops::{
    border_selection, colour_range_selection, contract_selection, expand_selection,
    feather_selection, grow_selection, similar_selection, smooth_selection,
};
use guazzo_core::shapes::{ShapeKind, ShapeSpec, draw_shape};
use guazzo_core::smart::smart_source_from_grid;
use guazzo_core::tiff::decode_tiff as core_decode_tiff;
use guazzo_core::tile::TileGrid;
use guazzo_core::transform::{TransformSpec, transform_layer};
use guazzo_format::psd::{document_to_psd, psd_to_document};
use serde_json::Value;
use sha2::{Digest, Sha256};

#[derive(Clone)]
struct State {
    json: String,
    active: i64,
}

struct Entry {
    label: String,
    before: State,
    after: State,
}

struct MirrorHistory {
    entries: Vec<Entry>,
    position: usize,
}

impl MirrorHistory {
    fn new() -> Self {
        Self {
            entries: Vec::new(),
            position: 0,
        }
    }

    fn push(&mut self, label: String, before: State, after: State) {
        self.entries.truncate(self.position);
        self.entries.push(Entry {
            label,
            before,
            after,
        });
        self.position += 1;
    }

    fn labels(&self) -> Vec<String> {
        self.entries.iter().map(|e| e.label.clone()).collect()
    }

    fn undo(&mut self) -> Option<State> {
        if self.position == 0 {
            return None;
        }
        self.position -= 1;
        Some(self.entries[self.position].before.clone())
    }

    fn redo(&mut self) -> Option<State> {
        if self.position >= self.entries.len() {
            return None;
        }
        let state = self.entries[self.position].after.clone();
        self.position += 1;
        Some(state)
    }
}

struct Backend {
    doc: Document,
    active: LayerId,
    history: MirrorHistory,
    saved: Option<String>,
    selection: Option<SelectionMask>,
    clip: Option<(i64, i64, Vec<u8>)>,
}

fn get_i64(op: &Value, key: &str) -> Result<i64, String> {
    op.get(key)
        .and_then(Value::as_i64)
        .ok_or_else(|| format!("runScenario: {key} must be an integer"))
}

fn get_bool(op: &Value, key: &str) -> Result<bool, String> {
    op.get(key)
        .and_then(Value::as_bool)
        .ok_or_else(|| format!("runScenario: {key} must be a boolean"))
}

fn get_str<'a>(op: &'a Value, key: &str) -> Result<&'a str, String> {
    op.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("runScenario: {key} must be a string"))
}
fn get_f64(op: &Value, key: &str) -> Result<f64, String> {
    op.get(key)
        .and_then(Value::as_f64)
        .ok_or_else(|| format!("runScenario: {key} must be a number"))
}

fn full_spec(op: &Value) -> Result<FullTransformSpec, String> {
    let num =
        |key: &str, default: f64| -> f64 { op.get(key).and_then(Value::as_f64).unwrap_or(default) };
    let arr = |key: &str, len: usize| -> Result<Vec<f64>, String> {
        let Some(a) = op.get(key).and_then(Value::as_array) else {
            return Ok(vec![0.0; len]);
        };
        if a.len() != len {
            return Err(format!("runScenario: {key} needs {len} numbers"));
        }
        a.iter()
            .map(|v| {
                v.as_f64()
                    .ok_or_else(|| format!("runScenario: {key} needs numbers"))
            })
            .collect()
    };
    let warp = op.get("warp");
    let enabled = warp
        .and_then(|w| w.get("enabled"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let grid = warp
        .and_then(|w| w.get("grid"))
        .and_then(Value::as_u64)
        .unwrap_or(5) as usize;
    let mut offsets = Vec::new();
    if let Some(list) = warp
        .and_then(|w| w.get("offsets"))
        .and_then(Value::as_array)
    {
        for pair in list {
            let a = pair
                .as_array()
                .ok_or_else(|| "runScenario: warp offsets need pairs".to_string())?;
            if a.len() != 2 {
                return Err("runScenario: warp offsets need pairs".to_string());
            }
            let x = a[0]
                .as_f64()
                .ok_or_else(|| "runScenario: warp offsets need numbers".to_string())?;
            let y = a[1]
                .as_f64()
                .ok_or_else(|| "runScenario: warp offsets need numbers".to_string())?;
            offsets.push([x, y]);
        }
    }
    let perspective = arr("perspective", 4)?;
    let reference = arr("reference", 2)?;
    let rx = if reference[0] == 0.0 {
        0.5
    } else {
        reference[0]
    };
    let ry = if reference[1] == 0.0 {
        0.5
    } else {
        reference[1]
    };
    Ok(FullTransformSpec {
        angle_deg: num("angleDeg", 0.0),
        scale_x: num("scaleX", 1.0),
        scale_y: num("scaleY", 1.0),
        dx: num("dx", 0.0),
        dy: num("dy", 0.0),
        skew_x: num("skewX", 0.0),
        skew_y: num("skewY", 0.0),
        perspective: [
            perspective[0],
            perspective[1],
            perspective[2],
            perspective[3],
        ],
        reference: [rx, ry],
        warp: WarpSpec {
            enabled,
            grid: grid.max(2),
            offsets,
        },
    })
}

impl Backend {
    fn new(width: i64, height: i64) -> Result<Self, String> {
        let mut doc = Document::new(width, height).map_err(|e| e.to_string())?;
        let active = doc.add_background("Background");
        Ok(Self {
            doc,
            active,
            history: MirrorHistory::new(),
            saved: None,
            selection: None,
            clip: None,
        })
    }

    fn project_json(&self) -> Result<String, String> {
        serde_json::to_string(&serialize_project(&self.doc, "case"))
            .map_err(|e| format!("runScenario: project JSON: {e}"))
    }

    fn active_index(&self) -> i64 {
        self.doc
            .all_layers()
            .iter()
            .position(|&id| id == self.active)
            .map(|at| at as i64)
            .unwrap_or(-1)
    }

    fn layer_at(&self, index: i64) -> Result<LayerId, String> {
        if index < 0 {
            return Err(format!("layer index {index} out of range"));
        }
        self.doc
            .all_layers()
            .get(index as usize)
            .copied()
            .ok_or_else(|| format!("layer index {index} out of range"))
    }

    fn top_index(&self, id: LayerId) -> Option<i64> {
        self.doc
            .layers
            .iter()
            .position(|l| l.id == id)
            .map(|at| at as i64)
    }

    fn restore(&mut self, state: &State) -> Result<(), String> {
        let value: Value = serde_json::from_str(&state.json)
            .map_err(|e| format!("runScenario: project parse: {e}"))?;
        let load = deserialize_project(&value)?;
        self.doc = load.doc;
        let all = self.doc.all_layers();
        self.active = all
            .get(state.active.max(0) as usize)
            .copied()
            .or_else(|| all.first().copied())
            .ok_or_else(|| "runScenario: restored document has no layers".to_string())?;
        Ok(())
    }

    fn clip_rect(&self) -> (i64, i64, i64, i64) {
        if let Some(b) = self.selection.as_ref().and_then(SelectionMask::bbox) {
            return (b.x, b.y, b.w, b.h);
        }
        (0, 0, self.doc.width, self.doc.height)
    }

    fn copy_pixels(
        &self,
        r: (i64, i64, i64, i64),
        merged: bool,
    ) -> Result<(i64, i64, Vec<u8>), String> {
        let (x, y, w, h) = r;
        if w <= 0 || h <= 0 {
            return Err("runScenario: empty clipboard rect".into());
        }
        let mut data = if merged {
            self.doc.composite_rect(x, y, w, h)?
        } else {
            let layer = self
                .doc
                .find(self.active)
                .ok_or_else(|| "runScenario: no active layer".to_string())?;
            let mut out = vec![0u8; (w as usize) * (h as usize) * 4];
            layer.grid.read_rect(x, y, w, h, &mut out)?;
            out
        };
        if let Some(mask) = &self.selection {
            for py in 0..h {
                for px in 0..w {
                    let cov = mask.alpha_at(x + px, y + py);
                    if cov == 255 {
                        continue;
                    }
                    let at = (py as usize * w as usize + px as usize) * 4 + 3;
                    data[at] = ((data[at] as u16 * cov as u16) / 255) as u8;
                }
            }
        }
        Ok((w, h, data))
    }

    fn crop_rgba(data: &[u8], cw: i64, sx: i64, sy: i64, w: i64, h: i64) -> Vec<u8> {
        let mut out = vec![0u8; (w as usize) * (h as usize) * 4];
        for py in 0..h {
            for px in 0..w {
                let src = ((sy + py) as usize * cw as usize + (sx + px) as usize) * 4;
                let dst = (py as usize * w as usize + px as usize) * 4;
                out[dst..dst + 4].copy_from_slice(&data[src..src + 4]);
            }
        }
        out
    }

    fn record(&mut self, label: &str, before: String, before_active: i64) -> Result<(), String> {
        let after = self.project_json()?;
        let after_active = self.active_index();
        self.history.push(
            label.to_string(),
            State {
                json: before,
                active: before_active,
            },
            State {
                json: after,
                active: after_active,
            },
        );
        Ok(())
    }

    fn run(&mut self, op: &Value) -> Result<(), String> {
        let name = get_str(op, "op")?;
        match name {
            "new" => {
                *self = Self::new(get_i64(op, "width")?, get_i64(op, "height")?)?;
            }
            "select" => {
                self.active = self.layer_at(get_i64(op, "index")?)?;
            }
            "add_above" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let id = self.doc.add_layer(get_str(op, "name")?);
                let from = self
                    .top_index(id)
                    .ok_or_else(|| "runScenario: new layer lost".to_string())?;
                self.doc
                    .move_layer_to(None, id, from, None, before_active + 1)?;
                self.active = id;
                self.record("Add Layer", before, before_active)?;
            }
            "fill" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let id = match op.get("index") {
                    Some(_) => self.layer_at(get_i64(op, "index")?)?,
                    None => self.active,
                };
                let rgba_val = op
                    .get("rgba")
                    .and_then(Value::as_array)
                    .ok_or_else(|| "runScenario: rgba must be an array".to_string())?;
                let mut colour = [0u8; 4];
                for (i, slot) in colour.iter_mut().enumerate() {
                    *slot = rgba_val.get(i).and_then(Value::as_f64).unwrap_or(0.0) as u8;
                }
                let width = get_i64(op, "width")?;
                let height = get_i64(op, "height")?;
                if width < 0 || height < 0 {
                    return Err("runScenario: fill needs non-negative dimensions".to_string());
                }
                let pixels = colour.repeat((width * height) as usize);
                self.doc
                    .find_mut(id)
                    .ok_or_else(|| "runScenario: fill layer is missing".to_string())?
                    .grid
                    .write_rect(get_i64(op, "x")?, get_i64(op, "y")?, width, height, &pixels)?;
                self.active = id;
                self.record("Fill", before, before_active)?;
            }
            "opacity" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let id = self.layer_at(get_i64(op, "index")?)?;
                let v = 0f64.max(100f64.min(get_f64(op, "percent")?.round())) as i64;
                let name = self
                    .doc
                    .find(id)
                    .map(|layer| layer.name.as_str())
                    .unwrap_or("Layer");
                let label = format!("Opacity {}% {}", v, name);
                if let Some(layer) = self.doc.find_mut(id) {
                    layer.opacity = v as f64 / 100.0;
                }
                self.record(&label, before, before_active)?;
            }
            "new_group_above" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let id = self.layer_at(get_i64(op, "index")?)?;
                self.active = self.doc.new_group_above(id, get_str(op, "name")?)?;
                self.record("New Group", before, before_active)?;
            }
            "group_layer" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let id = self.layer_at(get_i64(op, "index")?)?;
                self.active = self.doc.group_layer(id, get_str(op, "name")?)?;
                self.record("Group Layers", before, before_active)?;
            }
            "ungroup" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let id = self.layer_at(get_i64(op, "index")?)?;
                self.active = self.doc.ungroup(id)?;
                self.record("Ungroup", before, before_active)?;
            }
            "rename" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let id = self.layer_at(get_i64(op, "index")?)?;
                let name = get_str(op, "name")?;
                let prior = self
                    .doc
                    .find(id)
                    .map(|layer| layer.name.clone())
                    .unwrap_or_default();
                self.doc.set_layer_name(id, name)?;
                self.record(
                    &format!("Rename {} → {}", prior, name),
                    before,
                    before_active,
                )?;
            }
            "smart_convert" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let id = self.layer_at(get_i64(op, "index")?)?;
                let name = match self.doc.find(id) {
                    Some(l)
                        if l.smart.is_none() && l.children.is_empty() && l.text_data.is_none() =>
                    {
                        l.name.clone()
                    }
                    _ => return Ok(()),
                };
                let source = match self.doc.find_mut(id) {
                    Some(l) => match smart_source_from_grid(&l.grid) {
                        Some(s) => s,
                        None => return Ok(()),
                    },
                    None => return Ok(()),
                };
                match self.doc.find_mut(id) {
                    Some(l) => l.smart = Some(source),
                    None => return Ok(()),
                }
                self.record(
                    &format!("Convert to Smart Object — {}", name),
                    before,
                    before_active,
                )?;
            }
            "smart_rasterize" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let id = self.layer_at(get_i64(op, "index")?)?;
                let name = match self.doc.find(id) {
                    Some(l) if l.smart.is_some() => l.name.clone(),
                    _ => return Ok(()),
                };
                match self.doc.find_mut(id) {
                    Some(l) => l.smart = None,
                    None => return Ok(()),
                }
                self.record(
                    &format!("Rasterize Smart Object — {}", name),
                    before,
                    before_active,
                )?;
            }
            "effects_set" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let id = self.layer_at(get_i64(op, "index")?)?;
                let raw = op
                    .get("effects")
                    .ok_or_else(|| "effects_set: missing effects".to_string())?;
                let effects = normalize_layer_effects(Some(raw));
                let name = self
                    .doc
                    .find(id)
                    .map(|l| l.name.clone())
                    .unwrap_or_default();
                self.doc
                    .find_mut(id)
                    .ok_or_else(|| "no such layer".to_string())?
                    .effects = effects;
                self.record(&format!("Layer Style {}", name), before, before_active)?;
            }
            "tiff_import" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let id = self.layer_at(get_i64(op, "index")?)?;
                let raw = get_str(op, "tiff")?;
                let pad = if raw.ends_with("==") {
                    2
                } else if raw.ends_with('=') {
                    1
                } else {
                    0
                };
                let expected = raw.len() / 4 * 3 - pad;
                let bytes = base64_to_bytes(raw, expected)?;
                let img = core_decode_tiff(&bytes).map_err(|e| e.to_string())?;
                let layer = self
                    .doc
                    .find_mut(id)
                    .ok_or_else(|| "tiff_import: missing layer".to_string())?;
                layer.grid.write_rect(
                    get_i64(op, "x").unwrap_or(0),
                    get_i64(op, "y").unwrap_or(0),
                    img.width as i64,
                    img.height as i64,
                    &img.data,
                )?;
                self.record("TIFF Import", before, before_active)?;
            }
            "text_meta" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let mut json: serde_json::Value =
                    serde_json::from_str(&before).map_err(|e| e.to_string())?;
                let index = get_i64(op, "index")? as usize;
                let layers = json
                    .get_mut("layers")
                    .and_then(serde_json::Value::as_array_mut)
                    .ok_or_else(|| "text_meta: no layers".to_string())?;
                let layer = layers
                    .get_mut(index)
                    .ok_or_else(|| "text_meta: no such layer".to_string())?;
                layer["text"] = op
                    .get("text")
                    .cloned()
                    .ok_or_else(|| "text_meta: no text".to_string())?;
                let loaded = deserialize_project(&json)?;
                self.doc = loaded.doc;
                if let Some(id) = usize::try_from(before_active)
                    .ok()
                    .and_then(|i| self.doc.all_layers().get(i).copied())
                {
                    self.active = id;
                }
                self.record("Text Spans", before, before_active)?;
            }
            "mask_bake" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let id = self.layer_at(get_i64(op, "index")?)?;
                let (w, h) = (self.doc.width, self.doc.height);
                let mut mask =
                    TileGrid::new(w, h).map_err(|_| "mask_bake: bad mask size".to_string())?;
                for y in 0..h {
                    for x in 0..w {
                        set_mask_at(&mut mask, x, y, if x < w / 2 { 255 } else { 0 });
                    }
                }
                let layer = self
                    .doc
                    .find_mut(id)
                    .ok_or_else(|| "mask_bake: missing layer".to_string())?;
                layer.mask = Some(mask);
                layer.mask_hide = Some(false);
                self.doc.bake_layer_mask(id)?;
                self.record("Apply Layer Mask", before, before_active)?;
            }
            "mask_set" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let id = self.layer_at(get_i64(op, "index")?)?;
                if self.doc.find(id).and_then(|l| l.mask.as_ref()).is_none() {
                    self.doc
                        .attach_mask(id)
                        .ok_or_else(|| "mask_set: no layer".to_string())?;
                }
                let mask = self
                    .doc
                    .find_mut(id)
                    .and_then(|l| l.mask.as_mut())
                    .ok_or_else(|| "mask_set: no mask".to_string())?;
                set_mask_at(
                    mask,
                    get_i64(op, "x")?,
                    get_i64(op, "y")?,
                    get_i64(op, "value")? as u8,
                );
                self.record("Paint Mask", before, before_active)?;
            }
            "mask_dab" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let id = self.layer_at(get_i64(op, "index")?)?;
                if self.doc.find(id).and_then(|l| l.mask.as_ref()).is_none() {
                    self.doc
                        .attach_mask(id)
                        .ok_or_else(|| "mask_dab: no layer".to_string())?;
                }
                let mask = self
                    .doc
                    .find_mut(id)
                    .and_then(|l| l.mask.as_mut())
                    .ok_or_else(|| "mask_dab: no mask".to_string())?;
                paint_mask_dab(
                    mask,
                    get_f64(op, "x")?,
                    get_f64(op, "y")?,
                    get_f64(op, "radius")?,
                    get_f64(op, "hardness")?,
                    get_f64(op, "alpha")?,
                    get_i64(op, "value")? as u8,
                    op.get("empty")
                        .and_then(serde_json::Value::as_i64)
                        .unwrap_or(255) as u8,
                );
                self.record("Paint Mask", before, before_active)?;
            }
            "mask_fill" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let id = self.layer_at(get_i64(op, "index")?)?;
                if let Some(sel) = self.selection.clone() {
                    let hide = op
                        .get("hideOutside")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(true);
                    let mask = self
                        .doc
                        .attach_mask(id)
                        .ok_or_else(|| "mask_fill: no such layer".to_string())?;
                    fill_mask_from_selection(mask, &sel, hide, 255);
                }
                self.record("Fill Mask From Selection", before, before_active)?;
            }
            "mask_apply" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let id = self.layer_at(get_i64(op, "index")?)?;
                if self.doc.find(id).map(|l| l.mask.is_some()).unwrap_or(false) {
                    self.doc.bake_layer_mask(id)?;
                }
                self.record("Apply Layer Mask", before, before_active)?;
            }
            "visible" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let id = self.layer_at(get_i64(op, "index")?)?;
                self.doc.set_layer_visible(id, get_bool(op, "value")?)?;
                self.record("Show Layer", before, before_active)?;
            }
            "locked" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let id = self.layer_at(get_i64(op, "index")?)?;
                self.doc.set_layer_locked(id, get_bool(op, "value")?)?;
                self.record("Lock Layer", before, before_active)?;
            }
            "blend" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let id = self.layer_at(get_i64(op, "index")?)?;
                self.doc.set_layer_blend(id, get_str(op, "mode")?)?;
                let label = op
                    .get("label")
                    .and_then(Value::as_str)
                    .unwrap_or("Blend Mode");
                self.record(label, before, before_active)?;
            }
            "move" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let delta = get_i64(op, "delta")?;
                if let Some(from) = self.top_index(self.active) {
                    self.doc
                        .move_layer_to(None, self.active, from, None, from + delta)?;
                    if self.active_index() != before_active {
                        self.record("Move Layer", before, before_active)?;
                    }
                }
            }
            "delete" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let id = self.layer_at(get_i64(op, "index")?)?;
                let count_before = self.doc.all_layers().len();
                let at = get_i64(op, "index")?;
                self.doc.remove_layer(id);
                let next = at
                    .max(0)
                    .min(self.doc.all_layers().len().saturating_sub(1) as i64);
                self.active = self
                    .doc
                    .all_layers()
                    .get(next as usize)
                    .copied()
                    .unwrap_or(self.active);
                if self.doc.all_layers().len() < count_before {
                    self.record("Delete Layer", before, before_active)?;
                }
            }
            "duplicate" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let id = self.layer_at(get_i64(op, "index")?)?;
                let copy = self.doc.duplicate_layer(id)?;
                let from = self
                    .top_index(copy)
                    .ok_or_else(|| "runScenario: copy lost".to_string())?;
                self.doc
                    .move_layer_to(None, copy, from, None, at_index(op)? + 1)?;
                self.active = copy;
                self.record("Duplicate Layer", before, before_active)?;
            }
            "merge_down" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let below = self.doc.merge_down(self.active)?;
                self.active = below;
                self.record("Merge Down", before, before_active)?;
            }
            "flatten" => {
                let pixels = self.doc.composite()?;
                let width = self.doc.width;
                let height = self.doc.height;
                let mut next = Document::new(width, height).map_err(|e| e.to_string())?;
                let id = next.add_layer("Flattened");
                next.find_mut(id)
                    .ok_or_else(|| "runScenario: flattened layer missing".to_string())?
                    .grid
                    .write_rect(0, 0, width, height, &pixels)?;
                self.doc = next;
                self.active = id;
                self.history = MirrorHistory::new();
            }
            "undo" => {
                if let Some(state) = self.history.undo() {
                    self.restore(&state)?;
                }
            }
            "redo" => {
                if let Some(state) = self.history.redo() {
                    self.restore(&state)?;
                }
            }
            "rotate" => {
                let turns = get_i64(op, "turns")?;
                match turns {
                    1 => self.doc = rotate90(&self.doc, 1)?,
                    -1 => self.doc = rotate90(&self.doc, -1)?,
                    2 => self.doc = rotate180(&self.doc)?,
                    other => return Err(format!("runScenario: rotate turns {other} unsupported")),
                }
                self.active =
                    self.doc.all_layers().last().copied().ok_or_else(|| {
                        "runScenario: transformed document has no layers".to_string()
                    })?;
                self.history = MirrorHistory::new();
            }
            "flip" => {
                self.doc = flip(&self.doc, get_str(op, "axis")?)?;
                self.active =
                    self.doc.all_layers().last().copied().ok_or_else(|| {
                        "runScenario: transformed document has no layers".to_string()
                    })?;
                self.history = MirrorHistory::new();
            }
            "canvas" => {
                self.doc = canvas_resize_document(
                    &self.doc,
                    get_i64(op, "width")?,
                    get_i64(op, "height")?,
                    get_f64(op, "ax")?,
                    get_f64(op, "ay")?,
                )?;
                self.active =
                    self.doc.all_layers().last().copied().ok_or_else(|| {
                        "runScenario: transformed document has no layers".to_string()
                    })?;
                self.history = MirrorHistory::new();
            }
            "resize" => {
                self.doc =
                    resize_document(&self.doc, get_i64(op, "width")?, get_i64(op, "height")?)?;
                self.active = self
                    .doc
                    .all_layers()
                    .last()
                    .copied()
                    .ok_or_else(|| "runScenario: resized document has no layers".to_string())?;
                self.history = MirrorHistory::new();
            }
            "crop" => {
                self.doc = crop_document(
                    &self.doc,
                    get_i64(op, "x")?,
                    get_i64(op, "y")?,
                    get_i64(op, "width")?,
                    get_i64(op, "height")?,
                )?;
                self.active =
                    self.doc.all_layers().last().copied().ok_or_else(|| {
                        "runScenario: transformed document has no layers".to_string()
                    })?;
                self.history = MirrorHistory::new();
            }
            "patternstamp" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let pattern_value = op
                    .get("pattern")
                    .ok_or_else(|| "runScenario: pattern must be an object".to_string())?;
                let pattern = normalize_fill_pattern(Some(pattern_value));
                let mut rgb = [0u8; 3];
                if let Some(color) = op.get("color").and_then(Value::as_array) {
                    for (slot, value) in rgb.iter_mut().zip(color.iter().take(3)) {
                        *slot = value.as_f64().unwrap_or(0.0) as u8;
                    }
                }
                let mut opts = DabOptions::new(
                    get_f64(op, "x")?,
                    get_f64(op, "y")?,
                    get_f64(op, "radius")?,
                    rgb,
                    "normal",
                );
                opts.hardness = op.get("hardness").and_then(Value::as_f64).unwrap_or(1.0);
                opts.alpha = op.get("alpha").and_then(Value::as_f64).unwrap_or(1.0);
                opts.pattern = Some(&pattern);
                opts.pattern_scale = op
                    .get("patternScale")
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0);
                let layer = self
                    .doc
                    .find_mut(self.active)
                    .ok_or_else(|| "runScenario: paint layer is missing".to_string())?;
                stamp_dab(&mut layer.grid, &opts, None);
                self.record("Pattern Stamp", before, before_active)?;
            }
            "pencil" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let color = op
                    .get("color")
                    .and_then(Value::as_array)
                    .ok_or_else(|| "runScenario: color must be an array".to_string())?;
                let mut rgb = [0u8; 3];
                for (slot, value) in rgb.iter_mut().zip(color.iter().take(3)) {
                    *slot = value.as_f64().unwrap_or(0.0) as u8;
                }
                let mode = op.get("mode").and_then(Value::as_str).unwrap_or("normal");
                let mut opts = DabOptions::new(
                    get_f64(op, "x")?,
                    get_f64(op, "y")?,
                    get_f64(op, "radius")?,
                    rgb,
                    mode,
                );
                opts.hardness = op.get("hardness").and_then(Value::as_f64).unwrap_or(1.0);
                opts.alpha = op.get("alpha").and_then(Value::as_f64).unwrap_or(1.0);
                opts.hard = true;
                let layer = self
                    .doc
                    .find_mut(self.active)
                    .ok_or_else(|| "runScenario: paint layer is missing".to_string())?;
                stamp_dab(&mut layer.grid, &opts, None);
                self.record("Paint", before, before_active)?;
            }
            "dab" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let color = op
                    .get("color")
                    .and_then(Value::as_array)
                    .ok_or_else(|| "runScenario: color must be an array".to_string())?;
                let mut rgb = [0u8; 3];
                for (slot, value) in rgb.iter_mut().zip(color.iter().take(3)) {
                    *slot = value.as_f64().unwrap_or(0.0) as u8;
                }
                let mode = op.get("mode").and_then(Value::as_str).unwrap_or("normal");
                let mut opts = DabOptions::new(
                    get_f64(op, "x")?,
                    get_f64(op, "y")?,
                    get_f64(op, "radius")?,
                    rgb,
                    mode,
                );
                opts.hardness = op.get("hardness").and_then(Value::as_f64).unwrap_or(1.0);
                opts.alpha = op.get("alpha").and_then(Value::as_f64).unwrap_or(1.0);
                let layer = self
                    .doc
                    .find_mut(self.active)
                    .ok_or_else(|| "runScenario: paint layer is missing".to_string())?;
                stamp_dab(&mut layer.grid, &opts, None);
                self.record("Paint", before, before_active)?;
            }
            "content_fill" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let selection = self
                    .selection
                    .clone()
                    .ok_or_else(|| "runScenario: no selection".to_string())?;
                let rect = HealRect {
                    x: get_f64(op, "x")? as i64,
                    y: get_f64(op, "y")? as i64,
                    w: get_f64(op, "width")? as i64,
                    h: get_f64(op, "height")? as i64,
                };
                let touched = match self.doc.find_mut(self.active) {
                    Some(layer) => core_content_aware_fill(
                        &mut layer.grid,
                        rect,
                        Some(&selection),
                        HealOptions::default(),
                    )
                    .is_some(),
                    None => return Err("runScenario: heal layer is missing".to_string()),
                };
                if touched {
                    self.record("Smart Fill", before, before_active)?;
                }
            }
            "spotheal" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let selection = self
                    .selection
                    .clone()
                    .ok_or_else(|| "runScenario: no selection".to_string())?;
                let rect = HealRect {
                    x: get_f64(op, "x")? as i64,
                    y: get_f64(op, "y")? as i64,
                    w: get_f64(op, "width")? as i64,
                    h: get_f64(op, "height")? as i64,
                };
                let touched = match self.doc.find_mut(self.active) {
                    Some(layer) => spot_heal(
                        &mut layer.grid,
                        rect,
                        Some(&selection),
                        HealOptions::default(),
                    )
                    .is_some(),
                    None => return Err("runScenario: heal layer is missing".to_string()),
                };
                if touched {
                    self.record("Spot Healing", before, before_active)?;
                }
            }
            "patch" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let selection = self
                    .selection
                    .clone()
                    .ok_or_else(|| "runScenario: no selection".to_string())?;
                let touched = match self.doc.find_mut(self.active) {
                    Some(layer) => patch_from_offset(
                        &mut layer.grid,
                        Some(&selection),
                        get_f64(op, "dx")? as i64,
                        get_f64(op, "dy")? as i64,
                    )
                    .is_some(),
                    None => return Err("runScenario: patch layer is missing".to_string()),
                };
                if touched {
                    self.record("Patch", before, before_active)?;
                }
            }
            "clone" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let opts = CloneOptions {
                    dab: RetouchDab::new(
                        get_f64(op, "x")?,
                        get_f64(op, "y")?,
                        get_f64(op, "radius")?,
                        op.get("hardness").and_then(Value::as_f64).unwrap_or(1.0),
                    ),
                    offset_x: get_f64(op, "offsetX")? as i64,
                    offset_y: get_f64(op, "offsetY")? as i64,
                    alpha: op.get("alpha").and_then(Value::as_f64).unwrap_or(0.85),
                };
                let touched = match self.doc.find_mut(self.active) {
                    Some(layer) => clone_dab(&mut layer.grid, opts).is_some(),
                    None => return Err("runScenario: clone layer is missing".to_string()),
                };
                if touched {
                    self.record("Clone", before, before_active)?;
                }
            }
            "smudge" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let opts = SmudgeOptions {
                    dab: RetouchDab::new(
                        get_f64(op, "x")?,
                        get_f64(op, "y")?,
                        get_f64(op, "radius")?,
                        op.get("hardness").and_then(Value::as_f64).unwrap_or(1.0),
                    ),
                    from_x: get_f64(op, "fromX")?,
                    from_y: get_f64(op, "fromY")?,
                    strength: get_f64(op, "strength")?,
                };
                let touched = match self.doc.find_mut(self.active) {
                    Some(layer) => smudge_dab(&mut layer.grid, opts).is_some(),
                    None => return Err("runScenario: smudge layer is missing".to_string()),
                };
                if touched {
                    self.record("Smudge", before, before_active)?;
                }
            }
            "focus" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let mode = match op.get("mode").and_then(Value::as_str).unwrap_or("blur") {
                    "sharpen" => FocusMode::Sharpen,
                    _ => FocusMode::Blur,
                };
                let opts = FocusOptions {
                    dab: RetouchDab::new(
                        get_f64(op, "x")?,
                        get_f64(op, "y")?,
                        get_f64(op, "radius")?,
                        op.get("hardness").and_then(Value::as_f64).unwrap_or(1.0),
                    ),
                    strength: get_f64(op, "strength")?,
                    mode,
                };
                let touched = match self.doc.find_mut(self.active) {
                    Some(layer) => focus_dab(&mut layer.grid, opts).is_some(),
                    None => return Err("runScenario: focus layer is missing".to_string()),
                };
                if touched {
                    self.record("Focus", before, before_active)?;
                }
            }
            "sponge" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let mode = match op.get("mode").and_then(Value::as_str).unwrap_or("saturate") {
                    "desaturate" => SpongeMode::Desaturate,
                    _ => SpongeMode::Saturate,
                };
                let opts = SpongeOptions {
                    dab: RetouchDab::new(
                        get_f64(op, "x")?,
                        get_f64(op, "y")?,
                        get_f64(op, "radius")?,
                        op.get("hardness").and_then(Value::as_f64).unwrap_or(1.0),
                    ),
                    amount: get_f64(op, "amount")?,
                    mode,
                    vibrance: op.get("vibrance").and_then(Value::as_bool).unwrap_or(false),
                };
                let touched = match self.doc.find_mut(self.active) {
                    Some(layer) => sponge_dab(&mut layer.grid, opts).is_some(),
                    None => return Err("runScenario: sponge layer is missing".to_string()),
                };
                if touched {
                    self.record("Sponge", before, before_active)?;
                }
            }
            "dodgeburn" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let mode = match op.get("mode").and_then(Value::as_str).unwrap_or("dodge") {
                    "burn" => DodgeBurnMode::Burn,
                    _ => DodgeBurnMode::Dodge,
                };
                let range = match op
                    .get("range")
                    .and_then(Value::as_str)
                    .unwrap_or("midtones")
                {
                    "shadows" => ToneRange::Shadows,
                    "highlights" => ToneRange::Highlights,
                    _ => ToneRange::Midtones,
                };
                let opts = DodgeBurnOptions {
                    dab: RetouchDab::new(
                        get_f64(op, "x")?,
                        get_f64(op, "y")?,
                        get_f64(op, "radius")?,
                        op.get("hardness").and_then(Value::as_f64).unwrap_or(1.0),
                    ),
                    amount: get_f64(op, "amount")?,
                    mode,
                    range,
                };
                let touched = match self.doc.find_mut(self.active) {
                    Some(layer) => dodge_burn_dab(&mut layer.grid, opts).is_some(),
                    None => return Err("runScenario: dodge/burn layer is missing".to_string()),
                };
                if touched {
                    self.record("Dodge / Burn", before, before_active)?;
                }
            }
            "redeye" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let opts = RedEyeOptions {
                    dab: RetouchDab::new(
                        get_f64(op, "x")?,
                        get_f64(op, "y")?,
                        get_f64(op, "radius")?,
                        op.get("hardness").and_then(Value::as_f64).unwrap_or(1.0),
                    ),
                    darken: op.get("darken").and_then(Value::as_f64).unwrap_or(0.8),
                };
                let touched = match self.doc.find_mut(self.active) {
                    Some(layer) => red_eye_dab(&mut layer.grid, opts).is_some(),
                    None => return Err("runScenario: red eye layer is missing".to_string()),
                };
                if touched {
                    self.record("Red Eye", before, before_active)?;
                }
            }
            "bgerase" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let rgb = |key: &str| -> Result<[u8; 3], String> {
                    let arr = op
                        .get(key)
                        .and_then(Value::as_array)
                        .ok_or_else(|| format!("runScenario: {key} must be an array"))?;
                    let mut out = [0u8; 3];
                    for (slot, value) in out.iter_mut().zip(arr.iter().take(3)) {
                        *slot = value.as_f64().unwrap_or(0.0) as u8;
                    }
                    Ok(out)
                };
                let opts = BgEraseOptions {
                    radius: get_f64(op, "radius")?,
                    hardness: op.get("hardness").and_then(Value::as_f64).unwrap_or(1.0),
                    target: rgb("target")?,
                    tolerance: op.get("tolerance").and_then(Value::as_f64).unwrap_or(0.0),
                    clip: None,
                    mask: None,
                };
                let touched = match self.doc.find_mut(self.active) {
                    Some(layer) => background_erase_dab(
                        &mut layer.grid,
                        get_f64(op, "x")?,
                        get_f64(op, "y")?,
                        opts,
                    )
                    .is_some(),
                    None => {
                        return Err("runScenario: background erase layer is missing".to_string());
                    }
                };
                if touched {
                    self.record("Background Erase", before, before_active)?;
                }
            }
            "colourreplace" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let rgb = |key: &str| -> Result<[u8; 3], String> {
                    let arr = op
                        .get(key)
                        .and_then(Value::as_array)
                        .ok_or_else(|| format!("runScenario: {key} must be an array"))?;
                    let mut out = [0u8; 3];
                    for (slot, value) in out.iter_mut().zip(arr.iter().take(3)) {
                        *slot = value.as_f64().unwrap_or(0.0) as u8;
                    }
                    Ok(out)
                };
                let opts = ReplaceColourOptions {
                    radius: get_f64(op, "radius")?,
                    hardness: op.get("hardness").and_then(Value::as_f64).unwrap_or(1.0),
                    target: rgb("target")?,
                    tolerance: op.get("tolerance").and_then(Value::as_f64).unwrap_or(0.0),
                    colour: rgb("colour")?,
                    clip: None,
                    mask: None,
                };
                let touched = match self.doc.find_mut(self.active) {
                    Some(layer) => replace_colour_dab(
                        &mut layer.grid,
                        get_f64(op, "x")?,
                        get_f64(op, "y")?,
                        opts,
                    )
                    .is_some(),
                    None => return Err("runScenario: colour replace layer is missing".to_string()),
                };
                if touched {
                    self.record("Replace Colour", before, before_active)?;
                }
            }
            "flood" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let color = op
                    .get("color")
                    .and_then(Value::as_array)
                    .ok_or_else(|| "runScenario: color must be an array".to_string())?;
                let rgba = Rgba {
                    r: color.first().and_then(Value::as_f64).unwrap_or(0.0) as u8,
                    g: color.get(1).and_then(Value::as_f64).unwrap_or(0.0) as u8,
                    b: color.get(2).and_then(Value::as_f64).unwrap_or(0.0) as u8,
                    a: color.get(3).and_then(Value::as_f64).unwrap_or(255.0) as u8,
                };
                let opts = FloodOptions {
                    tolerance: Some(op.get("tolerance").and_then(Value::as_i64).unwrap_or(0)),
                    contiguous: Some(
                        op.get("contiguous")
                            .and_then(Value::as_bool)
                            .unwrap_or(true),
                    ),
                    mask: None,
                };
                let layer = self
                    .doc
                    .find_mut(self.active)
                    .ok_or_else(|| "runScenario: flood layer is missing".to_string())?;
                flood_fill(
                    &mut layer.grid,
                    get_f64(op, "x")? as i64,
                    get_f64(op, "y")? as i64,
                    rgba,
                    opts,
                );
                self.record("Paint Bucket", before, before_active)?;
            }
            "gradient" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let spec_value = op
                    .get("spec")
                    .ok_or_else(|| "runScenario: spec is required".to_string())?;
                let kind = match spec_value
                    .get("kind")
                    .and_then(Value::as_str)
                    .unwrap_or("linear")
                {
                    "radial" => GradientKind::Radial,
                    _ => GradientKind::Linear,
                };
                let stop = |key: &str| -> Result<GradientStop, String> {
                    let stop = spec_value
                        .get(key)
                        .ok_or_else(|| format!("runScenario: spec.{key} is required"))?;
                    let c = stop
                        .get("c")
                        .ok_or_else(|| format!("runScenario: spec.{key}.c is required"))?;
                    let num = |field: &str| -> f64 {
                        c.get(field).and_then(Value::as_f64).unwrap_or(0.0)
                    };
                    Ok(GradientStop {
                        x: stop.get("x").and_then(Value::as_f64).unwrap_or(0.0),
                        y: stop.get("y").and_then(Value::as_f64).unwrap_or(0.0),
                        c: GradColor {
                            r: num("r"),
                            g: num("g"),
                            b: num("b"),
                            a: num("a"),
                        },
                    })
                };
                let spec = GradientSpec {
                    kind,
                    from: stop("from")?,
                    to: stop("to")?,
                };
                let layer = self
                    .doc
                    .find_mut(self.active)
                    .ok_or_else(|| "runScenario: gradient layer is missing".to_string())?;
                fill_gradient(
                    &mut layer.grid,
                    get_f64(op, "x")?,
                    get_f64(op, "y")?,
                    get_f64(op, "w")?,
                    get_f64(op, "h")?,
                    &spec,
                    None,
                );
                self.record(
                    &format!(
                        "Gradient {}",
                        if kind == GradientKind::Radial {
                            "radial"
                        } else {
                            "linear"
                        }
                    ),
                    before,
                    before_active,
                )?;
            }
            "erase_region" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let (px, w, h, mask) = {
                    let layer = self
                        .doc
                        .find(self.active)
                        .ok_or_else(|| "runScenario: erase layer is missing".to_string())?;
                    (
                        sample_grid(&layer.grid, self.doc.width, self.doc.height)?,
                        self.doc.width,
                        self.doc.height,
                        self.selection.clone(),
                    )
                };
                let mask_ref = mask.as_ref().map(|s| s as &dyn PixelMask);
                let layer = self
                    .doc
                    .find_mut(self.active)
                    .ok_or_else(|| "runScenario: erase layer is missing".to_string())?;
                erase_region(
                    &mut layer.grid,
                    &px,
                    w,
                    h,
                    get_f64(op, "x")? as i64,
                    get_f64(op, "y")? as i64,
                    FloodOptions {
                        tolerance: Some(op.get("tolerance").and_then(Value::as_i64).unwrap_or(0)),
                        contiguous: Some(
                            op.get("contiguous")
                                .and_then(Value::as_bool)
                                .unwrap_or(true),
                        ),
                        mask: mask_ref,
                    },
                    op.get("antialias").and_then(Value::as_bool).unwrap_or(true),
                );
                self.record("Magic Eraser", before, before_active)?;
            }
            "wand" => {
                let layer = self
                    .doc
                    .find(self.active)
                    .ok_or_else(|| "runScenario: wand layer is missing".to_string())?;
                let px = sample_grid(&layer.grid, self.doc.width, self.doc.height)?;
                let found = magic_wand(
                    &px,
                    self.doc.width,
                    self.doc.height,
                    get_f64(op, "x")? as i64,
                    get_f64(op, "y")? as i64,
                    RegionOptions {
                        tolerance: Some(op.get("tolerance").and_then(Value::as_i64).unwrap_or(0)),
                        contiguous: Some(
                            op.get("contiguous")
                                .and_then(Value::as_bool)
                                .unwrap_or(true),
                        ),
                    },
                    op.get("antialias").and_then(Value::as_bool).unwrap_or(true),
                )
                .ok_or_else(|| "runScenario: wand: nothing selected".to_string())?;
                self.selection = Some(found.0);
            }
            "quickselect" => {
                let layer = self
                    .doc
                    .find(self.active)
                    .ok_or_else(|| "runScenario: quickselect layer is missing".to_string())?;
                let px = sample_grid(&layer.grid, self.doc.width, self.doc.height)?;
                let found = magic_wand(
                    &px,
                    self.doc.width,
                    self.doc.height,
                    get_f64(op, "x")? as i64,
                    get_f64(op, "y")? as i64,
                    RegionOptions {
                        tolerance: Some(op.get("tolerance").and_then(Value::as_i64).unwrap_or(32)),
                        contiguous: Some(true),
                    },
                    true,
                )
                .ok_or_else(|| "runScenario: quickselect: nothing selected".to_string())?;
                let region = found.0;
                let box_rect = found.1;
                if self.selection.is_none() {
                    self.selection = Some(SelectionMask::new(self.doc.width, self.doc.height));
                }
                let mode = op.get("mode").and_then(Value::as_str).unwrap_or("add");
                if let Some(mask) = self.selection.as_mut() {
                    for yy in box_rect.y..box_rect.y + box_rect.h {
                        for xx in box_rect.x..box_rect.x + box_rect.w {
                            let a = region.alpha_at(xx, yy);
                            if a == 0 {
                                continue;
                            }
                            let prev = mask.alpha_at(xx, yy);
                            if mode == "subtract" {
                                if prev > 0 {
                                    mask.set_alpha(xx, yy, prev.saturating_sub(a));
                                }
                            } else if a > prev {
                                mask.set_alpha(xx, yy, a);
                            }
                        }
                    }
                }
            }
            "copy" => {
                let merged = op.get("merged").and_then(Value::as_bool).unwrap_or(false);
                self.clip = Some(self.copy_pixels(self.clip_rect(), merged)?);
            }
            "cut" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let r = self.clip_rect();
                self.clip = Some(self.copy_pixels(r, false)?);
                if let Some(mask) = self.selection.clone() {
                    let layer = self
                        .doc
                        .find_mut(self.active)
                        .ok_or_else(|| "runScenario: no active layer".to_string())?;
                    clear_masked(&mut layer.grid, &mask);
                } else {
                    let (x, y, w, h) = r;
                    let layer = self
                        .doc
                        .find_mut(self.active)
                        .ok_or_else(|| "runScenario: no active layer".to_string())?;
                    layer.grid.fill_rect(x, y, w, h, [0, 0, 0, 0]);
                }
                self.record("Cut", before, before_active)?;
            }
            "paste" => {
                let (cw, ch, data) = self
                    .clip
                    .clone()
                    .ok_or_else(|| "runScenario: no clipboard".to_string())?;
                let before = self.project_json()?;
                let before_active = self.active_index();
                let w = cw.min(self.doc.width);
                let h = ch.min(self.doc.height);
                if w <= 0 || h <= 0 {
                    return Err("runScenario: empty paste".into());
                }
                let x = (self.doc.width - w) / 2;
                let y = (self.doc.height - h) / 2;
                let sx = (cw - w).max(0) / 2;
                let sy = (ch - h).max(0) / 2;
                let name = format!("Pasted {} × {}", cw, ch);
                let id = self.doc.add_layer(&name);
                let layer = self
                    .doc
                    .find_mut(id)
                    .ok_or_else(|| "runScenario: paste layer lost".to_string())?;
                let cropped = Self::crop_rgba(&data, cw, sx, sy, w, h);
                layer.grid.write_rect(x, y, w, h, &cropped)?;
                self.active = id;
                self.record("Add Layer", before, before_active)?;
            }
            "select_all" => {
                let mut mask = SelectionMask::new(self.doc.width, self.doc.height);
                mask.select_rect(0.0, 0.0, self.doc.width as f64, self.doc.height as f64);
                self.selection = Some(mask);
            }
            "quickmask_dab" => {
                if self.selection.is_none() {
                    self.selection = Some(SelectionMask::new(self.doc.width, self.doc.height));
                }
                let r = get_f64(op, "radius")?;
                let x = get_f64(op, "x")?;
                let y = get_f64(op, "y")?;
                let target = get_i64(op, "target")? as u8;
                let sel = self.selection.as_mut().unwrap();
                let w = sel.width();
                let h = sel.height();
                let lim = r.round() as i64;
                for yy in -lim..=lim {
                    for xx in -lim..=lim {
                        if (xx as f64) * (xx as f64) + (yy as f64) * (yy as f64) > r * r {
                            continue;
                        }
                        let gx = (x + xx as f64).round() as i64;
                        let gy = (y + yy as f64).round() as i64;
                        if gx >= 0 && gy >= 0 && gx < w && gy < h {
                            sel.set_alpha(gx, gy, target);
                        }
                    }
                }
            }
            "deselect" => {
                self.selection = None;
            }
            "select_rect" => {
                let mut mask = SelectionMask::new(self.doc.width, self.doc.height);
                mask.select_rect(
                    get_f64(op, "x")?,
                    get_f64(op, "y")?,
                    get_f64(op, "width")?,
                    get_f64(op, "height")?,
                );
                self.selection = Some(mask);
            }
            "select_ellipse" => {
                let mut mask = SelectionMask::new(self.doc.width, self.doc.height);
                mask.select_ellipse(
                    get_f64(op, "x")?,
                    get_f64(op, "y")?,
                    get_f64(op, "width")?,
                    get_f64(op, "height")?,
                );
                self.selection = Some(mask);
            }
            "magnetic" => {
                let arr = op
                    .get("points")
                    .and_then(Value::as_array)
                    .ok_or_else(|| "runScenario: magnetic needs points".to_string())?;
                let mut pts = Vec::with_capacity(arr.len());
                for point in arr {
                    let pair = point
                        .as_array()
                        .ok_or_else(|| "runScenario: bad magnetic point".to_string())?;
                    if pair.len() < 2 {
                        return Err("runScenario: bad magnetic point".to_string());
                    }
                    let x = pair[0]
                        .as_f64()
                        .ok_or_else(|| "runScenario: bad magnetic x".to_string())?;
                    let y = pair[1]
                        .as_f64()
                        .ok_or_else(|| "runScenario: bad magnetic y".to_string())?;
                    pts.push(MagneticPt { x, y });
                }
                let pixels = self.doc.composite()?;
                let radius = op.get("radius").and_then(Value::as_f64).unwrap_or(4.0);
                let snapped = snap_to_edges(&pixels, self.doc.width, self.doc.height, &pts, radius);
                let nonzero = op.get("winding").and_then(Value::as_str) == Some("nonzero");
                let poly: Vec<[f64; 2]> = snapped.into_iter().map(|p| [p.x, p.y]).collect();
                let mut mask = SelectionMask::new(self.doc.width, self.doc.height);
                let _ = mask.select_polygon(&poly, nonzero);
                self.selection = Some(mask);
            }
            "select_polygon" => {
                let arr = op
                    .get("points")
                    .and_then(Value::as_array)
                    .ok_or_else(|| "runScenario: select_polygon needs points".to_string())?;
                let mut pts: Vec<[f64; 2]> = Vec::with_capacity(arr.len());
                for point in arr {
                    let pair = point
                        .as_array()
                        .ok_or_else(|| "runScenario: bad polygon point".to_string())?;
                    if pair.len() < 2 {
                        return Err("runScenario: bad polygon point".to_string());
                    }
                    let x = pair[0]
                        .as_f64()
                        .ok_or_else(|| "runScenario: bad polygon x".to_string())?;
                    let y = pair[1]
                        .as_f64()
                        .ok_or_else(|| "runScenario: bad polygon y".to_string())?;
                    pts.push([x, y]);
                }
                let nonzero = op.get("winding").and_then(Value::as_str) == Some("nonzero");
                let mut mask = SelectionMask::new(self.doc.width, self.doc.height);
                let _ = mask.select_polygon(&pts, nonzero);
                self.selection = Some(mask);
            }
            "invertselection" => {
                let mask = self
                    .selection
                    .as_mut()
                    .ok_or_else(|| "runScenario: no selection".to_string())?;
                mask.invert();
            }
            "colourrangeselection" => {
                let px = {
                    let layer = self
                        .doc
                        .find(self.active)
                        .ok_or_else(|| "runScenario: colour range layer is missing".to_string())?;
                    sample_grid(&layer.grid, self.doc.width, self.doc.height)?
                };
                let colour = [0usize, 1, 2].map(|i| {
                    op.get("colour")
                        .and_then(Value::as_array)
                        .and_then(|a| a.get(i))
                        .and_then(Value::as_f64)
                        .map(|v| v as u8)
                        .unwrap_or(0)
                });
                let fuzziness = op.get("fuzziness").and_then(Value::as_f64).unwrap_or(40.0);
                self.selection = Some(colour_range_selection(
                    &px,
                    self.doc.width as usize,
                    self.doc.height as usize,
                    colour,
                    fuzziness,
                ));
            }
            "similarselection" => {
                let mask = self
                    .selection
                    .take()
                    .ok_or_else(|| "runScenario: similar needs a selection".to_string())?;
                let layer = self
                    .doc
                    .find(self.active)
                    .ok_or_else(|| "runScenario: similar layer is missing".to_string())?;
                let px = sample_grid(&layer.grid, self.doc.width, self.doc.height)?;
                let tolerance = op.get("tolerance").and_then(Value::as_f64).unwrap_or(32.0);
                self.selection = Some(similar_selection(
                    &mask,
                    &px,
                    self.doc.width as usize,
                    self.doc.height as usize,
                    tolerance,
                ));
            }
            "growselection" => {
                let mask = self
                    .selection
                    .take()
                    .ok_or_else(|| "runScenario: grow needs a selection".to_string())?;
                let layer = self
                    .doc
                    .find(self.active)
                    .ok_or_else(|| "runScenario: grow layer is missing".to_string())?;
                let px = sample_grid(&layer.grid, self.doc.width, self.doc.height)?;
                let tolerance = op.get("tolerance").and_then(Value::as_f64).unwrap_or(32.0);
                self.selection = Some(grow_selection(
                    &mask,
                    &px,
                    self.doc.width as usize,
                    self.doc.height as usize,
                    tolerance,
                ));
            }
            "borderselection" => {
                let mask = self
                    .selection
                    .take()
                    .ok_or_else(|| "runScenario: border needs a selection".to_string())?;
                let width = op.get("width").and_then(Value::as_f64).unwrap_or(4.0);
                self.selection = Some(border_selection(&mask, width));
            }
            "smoothselection" => {
                let mask = self
                    .selection
                    .take()
                    .ok_or_else(|| "runScenario: smooth needs a selection".to_string())?;
                let radius = op.get("radius").and_then(Value::as_f64).unwrap_or(2.0);
                self.selection = Some(smooth_selection(&mask, radius));
            }
            "featherselection" => {
                let mask = self
                    .selection
                    .take()
                    .ok_or_else(|| "runScenario: feather needs a selection".to_string())?;
                let radius = op.get("radius").and_then(Value::as_f64).unwrap_or(2.0);
                self.selection = Some(feather_selection(&mask, radius));
            }
            "expandselection" => {
                let mask = self
                    .selection
                    .take()
                    .ok_or_else(|| "runScenario: expand needs a selection".to_string())?;
                let radius = op.get("radius").and_then(Value::as_f64).unwrap_or(2.0);
                self.selection = Some(expand_selection(&mask, radius));
            }
            "contractselection" => {
                let mask = self
                    .selection
                    .take()
                    .ok_or_else(|| "runScenario: contract needs a selection".to_string())?;
                let radius = op.get("radius").and_then(Value::as_f64).unwrap_or(2.0);
                self.selection = Some(contract_selection(&mask, radius));
            }
            "refine" => {
                let mask = self
                    .selection
                    .take()
                    .ok_or_else(|| "runScenario: refine needs a selection".to_string())?;
                let layer = self
                    .doc
                    .find(self.active)
                    .ok_or_else(|| "runScenario: refine layer is missing".to_string())?;
                let px = sample_grid(&layer.grid, self.doc.width, self.doc.height)?;
                let opts = RefineOptions {
                    radius: op.get("radius").and_then(Value::as_f64).unwrap_or(8.0),
                    feather: op.get("feather").and_then(Value::as_f64).unwrap_or(0.0),
                    ..RefineOptions::default()
                };
                self.selection = Some(refine_selection(
                    &mask,
                    &px,
                    self.doc.width,
                    self.doc.height,
                    opts,
                ));
            }
            "spherizefilter" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let rect = FilterRect {
                    x: get_f64(op, "x")?,
                    y: get_f64(op, "y")?,
                    w: get_f64(op, "w")?,
                    h: get_f64(op, "h")?,
                };
                let amount = op.get("amount").and_then(|v| v.as_f64()).unwrap_or(50.0);
                let is_pinch = op.get("mode").and_then(|v| v.as_str()) == Some("pinch");
                let filter_mode = if is_pinch {
                    SpherizeMode::Pinch
                } else {
                    SpherizeMode::Spherize
                };
                let label = if is_pinch { "Pinch" } else { "Spherize" };
                let touched = self
                    .doc
                    .find_mut(self.active)
                    .map(|layer| {
                        spherize(&mut layer.grid, rect, amount, filter_mode);
                        true
                    })
                    .unwrap_or(false);
                if touched {
                    self.record(label, before, before_active)?;
                }
            }
            "motionblurfilter" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let rect = FilterRect {
                    x: get_f64(op, "x")?,
                    y: get_f64(op, "y")?,
                    w: get_f64(op, "w")?,
                    h: get_f64(op, "h")?,
                };
                let angle_deg = op.get("angleDeg").and_then(|v| v.as_f64()).unwrap_or(0.0);
                let distance = op.get("distance").and_then(|v| v.as_f64()).unwrap_or(12.0);
                let touched = self
                    .doc
                    .find_mut(self.active)
                    .map(|layer| {
                        motion_blur(&mut layer.grid, rect, angle_deg, distance, None);
                        true
                    })
                    .unwrap_or(false);
                if touched {
                    self.record("Motion Blur", before, before_active)?;
                }
            }
            "noisefilter" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let x = get_f64(op, "x")? as i64;
                let y = get_f64(op, "y")? as i64;
                let w = get_f64(op, "w")? as i64;
                let h = get_f64(op, "h")? as i64;
                let amount = op.get("amount").and_then(|v| v.as_f64()).unwrap_or(25.0);
                let touched = self
                    .doc
                    .find_mut(self.active)
                    .map(|layer| {
                        apply_filter(
                            &mut layer.grid,
                            x,
                            y,
                            w,
                            h,
                            ClassicFilterOptions {
                                kind: FilterKind::Noise,
                                amount,
                            },
                            None,
                        );
                        true
                    })
                    .unwrap_or(false);
                if touched {
                    self.record("Add Noise", before, before_active)?;
                }
            }
            "simpleadjust" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let x = get_f64(op, "x")? as i64;
                let y = get_f64(op, "y")? as i64;
                let w = get_f64(op, "w")? as i64;
                let h = get_f64(op, "h")? as i64;
                let kind = op
                    .get("kind")
                    .and_then(|v| v.as_str())
                    .unwrap_or("brightness");
                let amount = get_f64(op, "amount").unwrap_or(0.0);
                let label = match kind {
                    "brightness" => "Brightness",
                    "contrast" => "Contrast",
                    "saturation" => "Saturation",
                    "hue" => "Hue",
                    other => return Err(format!("unknown simple adjustment {other}")),
                };
                let touched = self
                    .doc
                    .find_mut(self.active)
                    .map(|layer| {
                        apply_simple_adjust_to_grid(&mut layer.grid, x, y, w, h, kind, amount);
                        true
                    })
                    .unwrap_or(false);
                if touched {
                    self.record(label, before, before_active)?;
                }
            }
            "adjustment" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let x = get_f64(op, "x")? as i64;
                let y = get_f64(op, "y")? as i64;
                let w = get_f64(op, "w")? as i64;
                let h = get_f64(op, "h")? as i64;
                let kind = op.get("kind").and_then(|v| v.as_str()).unwrap_or("invert");
                let amount =
                    op.get("amount")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(if kind == "posterize" {
                            4.0
                        } else if kind == "threshold" {
                            128.0
                        } else {
                            0.0
                        });
                let label = match kind {
                    "invert" => "Invert".to_string(),
                    "grayscale" => "Grayscale".to_string(),
                    "posterize" => format!("Posterize {}", amount as i64),
                    "threshold" => format!("Threshold {}", amount as i64),
                    other => return Err(format!("unknown adjustment {other}")),
                };
                let spec = match kind {
                    "posterize" => serde_json::json!({"kind":"posterize","posterizeLevels":amount}),
                    "threshold" => serde_json::json!({"kind":"threshold","thresholdLevel":amount}),
                    _ => {
                        serde_json::json!({"kind": if kind == "grayscale" { "desaturate" } else { kind }})
                    }
                };
                let touched = self
                    .doc
                    .find_mut(self.active)
                    .map(|layer| {
                        apply_adjust_to_grid(&mut layer.grid, x, y, w, h, &spec);
                        true
                    })
                    .unwrap_or(false);
                if touched {
                    self.record(&label, before, before_active)?;
                }
            }
            "classicfilter" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let x = get_f64(op, "x")? as i64;
                let y = get_f64(op, "y")? as i64;
                let w = get_f64(op, "w")? as i64;
                let h = get_f64(op, "h")? as i64;
                let kind = op.get("kind").and_then(|v| v.as_str()).unwrap_or("blur");
                let amount = op
                    .get("amount")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(if kind == "blur" { 4.0 } else { 50.0 });
                let (filter_kind, label) = match kind {
                    "blur" => (FilterKind::Blur, "Gaussian Blur"),
                    "sharpen" => (FilterKind::Sharpen, "Sharpen"),
                    "unsharp" => (FilterKind::Unsharp, "Unsharp Mask"),
                    other => return Err(format!("unknown classic filter {other}")),
                };
                let touched = self
                    .doc
                    .find_mut(self.active)
                    .map(|layer| {
                        apply_filter(
                            &mut layer.grid,
                            x,
                            y,
                            w,
                            h,
                            ClassicFilterOptions {
                                kind: filter_kind,
                                amount,
                            },
                            None,
                        );
                        true
                    })
                    .unwrap_or(false);
                if touched {
                    self.record(label, before, before_active)?;
                }
            }
            "pixelatefilter" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let x = get_f64(op, "x")? as i64;
                let y = get_f64(op, "y")? as i64;
                let w = get_f64(op, "w")? as i64;
                let h = get_f64(op, "h")? as i64;
                let amount = op.get("amount").and_then(|v| v.as_f64()).unwrap_or(8.0);
                let touched = self
                    .doc
                    .find_mut(self.active)
                    .map(|layer| {
                        apply_filter(
                            &mut layer.grid,
                            x,
                            y,
                            w,
                            h,
                            ClassicFilterOptions {
                                kind: FilterKind::Pixelate,
                                amount,
                            },
                            None,
                        );
                        true
                    })
                    .unwrap_or(false);
                if touched {
                    self.record("Pixelate", before, before_active)?;
                }
            }
            "ripplefilter" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let rect = FilterRect {
                    x: get_f64(op, "x")?,
                    y: get_f64(op, "y")?,
                    w: get_f64(op, "w")?,
                    h: get_f64(op, "h")?,
                };
                let amount = op.get("amount").and_then(|v| v.as_f64()).unwrap_or(10.0);
                let wavelength = op
                    .get("wavelength")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(30.0);
                let phase = op.get("phase").and_then(|v| v.as_f64()).unwrap_or(0.0);
                let touched = self
                    .doc
                    .find_mut(self.active)
                    .map(|layer| {
                        ripple(&mut layer.grid, rect, amount, wavelength, phase);
                        true
                    })
                    .unwrap_or(false);
                if touched {
                    self.record("Ripple", before, before_active)?;
                }
            }
            "polarcoordinatesfilter" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let rect = FilterRect {
                    x: get_f64(op, "x")?,
                    y: get_f64(op, "y")?,
                    w: get_f64(op, "w")?,
                    h: get_f64(op, "h")?,
                };
                let mode = if op.get("mode").and_then(|v| v.as_str()) == Some("polar-to-rect") {
                    PolarMode::PolarToRect
                } else {
                    PolarMode::RectToPolar
                };
                let touched = self
                    .doc
                    .find_mut(self.active)
                    .map(|layer| {
                        polar_coordinates(&mut layer.grid, rect, mode);
                        true
                    })
                    .unwrap_or(false);
                if touched {
                    self.record("Polar Coordinates", before, before_active)?;
                }
            }
            "wavefilter" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let rect = FilterRect {
                    x: get_f64(op, "x")?,
                    y: get_f64(op, "y")?,
                    w: get_f64(op, "w")?,
                    h: get_f64(op, "h")?,
                };
                let amplitude = op.get("amplitude").and_then(|v| v.as_f64()).unwrap_or(10.0);
                let wavelength = op
                    .get("wavelength")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(60.0);
                let phase = op.get("phase").and_then(|v| v.as_f64()).unwrap_or(0.0);
                let touched = self
                    .doc
                    .find_mut(self.active)
                    .map(|layer| {
                        wave(&mut layer.grid, rect, amplitude, wavelength, phase);
                        true
                    })
                    .unwrap_or(false);
                if touched {
                    self.record("Wave", before, before_active)?;
                }
            }
            "radialblurfilter" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let rect = FilterRect {
                    x: get_f64(op, "x")?,
                    y: get_f64(op, "y")?,
                    w: get_f64(op, "w")?,
                    h: get_f64(op, "h")?,
                };
                let amount = op.get("amount").and_then(|v| v.as_f64()).unwrap_or(30.0);
                let mode = if op.get("mode").and_then(|v| v.as_str()) == Some("spin") {
                    RadialMode::Spin
                } else {
                    RadialMode::Zoom
                };
                let label = if mode == RadialMode::Spin {
                    "Radial Blur (spin)"
                } else {
                    "Radial Blur (zoom)"
                };
                let touched = self
                    .doc
                    .find_mut(self.active)
                    .map(|layer| {
                        radial_blur(&mut layer.grid, rect, amount, mode, None, None);
                        true
                    })
                    .unwrap_or(false);
                if touched {
                    self.record(label, before, before_active)?;
                }
            }
            "twirlfilter" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let rect = FilterRect {
                    x: get_f64(op, "x")?,
                    y: get_f64(op, "y")?,
                    w: get_f64(op, "w")?,
                    h: get_f64(op, "h")?,
                };
                let angle_deg = op.get("angleDeg").and_then(|v| v.as_f64()).unwrap_or(120.0);
                let touched = self
                    .doc
                    .find_mut(self.active)
                    .map(|layer| {
                        twirl(&mut layer.grid, rect, angle_deg);
                        true
                    })
                    .unwrap_or(false);
                if touched {
                    self.record("Twirl", before, before_active)?;
                }
            }
            "lensflarefilter" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let rect = FilterRect {
                    x: get_f64(op, "x")?,
                    y: get_f64(op, "y")?,
                    w: get_f64(op, "w")?,
                    h: get_f64(op, "h")?,
                };
                let cx = get_f64(op, "cx")?;
                let cy = get_f64(op, "cy")?;
                let brightness = op
                    .get("brightness")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(100.0);
                let touched = self
                    .doc
                    .find_mut(self.active)
                    .map(|layer| {
                        lens_flare(&mut layer.grid, rect, cx, cy, brightness);
                        true
                    })
                    .unwrap_or(false);
                if touched {
                    self.record("Lens Flare", before, before_active)?;
                }
            }
            "oilpaintfilter" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let rect = FilterRect {
                    x: get_f64(op, "x")?,
                    y: get_f64(op, "y")?,
                    w: get_f64(op, "w")?,
                    h: get_f64(op, "h")?,
                };
                let radius = get_f64(op, "radius")?;
                let levels = op.get("levels").and_then(|v| v.as_u64()).unwrap_or(12) as usize;
                let touched = self
                    .doc
                    .find_mut(self.active)
                    .map(|layer| {
                        oil_paint(&mut layer.grid, rect, radius, levels);
                        true
                    })
                    .unwrap_or(false);
                if touched {
                    self.record("Oil Paint", before, before_active)?;
                }
            }
            "cloudsfilter" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let rect = FilterRect {
                    x: get_f64(op, "x")?,
                    y: get_f64(op, "y")?,
                    w: get_f64(op, "w")?,
                    h: get_f64(op, "h")?,
                };
                let seed = op.get("seed").and_then(|v| v.as_u64()).unwrap_or(8) as u32;
                let opacity = op.get("opacity").and_then(|v| v.as_f64()).unwrap_or(1.0);
                let mode = match op.get("mode").and_then(|v| v.as_str()) {
                    Some("difference") => CloudMode::Difference,
                    _ => CloudMode::Clouds,
                };
                let label = if mode == CloudMode::Difference {
                    "Difference Clouds"
                } else {
                    "Clouds"
                };
                let touched = self
                    .doc
                    .find_mut(self.active)
                    .map(|layer| {
                        clouds(&mut layer.grid, rect, seed, opacity, mode);
                        true
                    })
                    .unwrap_or(false);
                if touched {
                    self.record(label, before, before_active)?;
                }
            }
            "tracecontourfilter" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let rect = FilterRect {
                    x: get_f64(op, "x")?,
                    y: get_f64(op, "y")?,
                    w: get_f64(op, "w")?,
                    h: get_f64(op, "h")?,
                };
                let level = op.get("level").and_then(|v| v.as_f64()).unwrap_or(128.0);
                let touched = self
                    .doc
                    .find_mut(self.active)
                    .map(|layer| {
                        trace_contour(&mut layer.grid, rect, level);
                        true
                    })
                    .unwrap_or(false);
                if touched {
                    self.record("Trace Contour", before, before_active)?;
                }
            }
            "findedgesfilter" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let rect = FilterRect {
                    x: get_f64(op, "x")?,
                    y: get_f64(op, "y")?,
                    w: get_f64(op, "w")?,
                    h: get_f64(op, "h")?,
                };
                let touched = self
                    .doc
                    .find_mut(self.active)
                    .map(|layer| {
                        find_edges(&mut layer.grid, rect, None);
                        true
                    })
                    .unwrap_or(false);
                if touched {
                    self.record("Find Edges", before, before_active)?;
                }
            }
            "embossfilter" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let rect = FilterRect {
                    x: get_f64(op, "x")?,
                    y: get_f64(op, "y")?,
                    w: get_f64(op, "w")?,
                    h: get_f64(op, "h")?,
                };
                let angle_deg = op.get("angleDeg").and_then(|v| v.as_f64()).unwrap_or(135.0);
                let height = op.get("height").and_then(|v| v.as_f64()).unwrap_or(3.0);
                let amount = op.get("amount").and_then(|v| v.as_f64()).unwrap_or(100.0);
                let touched = self
                    .doc
                    .find_mut(self.active)
                    .map(|layer| {
                        emboss(&mut layer.grid, rect, angle_deg, height, amount);
                        true
                    })
                    .unwrap_or(false);
                if touched {
                    self.record("Emboss", before, before_active)?;
                }
            }
            "crystallizefilter" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let rect = FilterRect {
                    x: get_f64(op, "x")?,
                    y: get_f64(op, "y")?,
                    w: get_f64(op, "w")?,
                    h: get_f64(op, "h")?,
                };
                let cell = get_f64(op, "cell")?;
                let touched = self
                    .doc
                    .find_mut(self.active)
                    .map(|layer| {
                        crystallize(&mut layer.grid, rect, cell);
                        true
                    })
                    .unwrap_or(false);
                if touched {
                    self.record("Crystallize", before, before_active)?;
                }
            }
            "highpassfilter" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let rect = FilterRect {
                    x: get_f64(op, "x")?,
                    y: get_f64(op, "y")?,
                    w: get_f64(op, "w")?,
                    h: get_f64(op, "h")?,
                };
                let radius = get_f64(op, "radius")?;
                let touched = self
                    .doc
                    .find_mut(self.active)
                    .map(|layer| {
                        high_pass(&mut layer.grid, rect, radius);
                        true
                    })
                    .unwrap_or(false);
                if touched {
                    self.record("High Pass", before, before_active)?;
                }
            }
            "minmaxfilter" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let rect = FilterRect {
                    x: get_f64(op, "x")?,
                    y: get_f64(op, "y")?,
                    w: get_f64(op, "w")?,
                    h: get_f64(op, "h")?,
                };
                let radius = get_f64(op, "radius")?;
                let is_max = op.get("mode").and_then(Value::as_str) == Some("maximum");
                let touched = self
                    .doc
                    .find_mut(self.active)
                    .map(|layer| {
                        min_max(
                            &mut layer.grid,
                            rect,
                            radius,
                            if is_max {
                                MinMaxMode::Maximum
                            } else {
                                MinMaxMode::Minimum
                            },
                        );
                        true
                    })
                    .unwrap_or(false);
                if touched {
                    self.record(
                        if is_max { "Maximum" } else { "Minimum" },
                        before,
                        before_active,
                    )?;
                }
            }
            "offsetfilter" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let rect = FilterRect {
                    x: get_f64(op, "x")?,
                    y: get_f64(op, "y")?,
                    w: get_f64(op, "w")?,
                    h: get_f64(op, "h")?,
                };
                let dx = get_f64(op, "dx")?;
                let dy = get_f64(op, "dy")?;
                let touched = self
                    .doc
                    .find_mut(self.active)
                    .map(|layer| {
                        offset_filter(&mut layer.grid, rect, dx, dy);
                        true
                    })
                    .unwrap_or(false);
                if touched {
                    self.record("Offset", before, before_active)?;
                }
            }
            "solarize" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let rect = FilterRect {
                    x: get_f64(op, "x")?,
                    y: get_f64(op, "y")?,
                    w: get_f64(op, "w")?,
                    h: get_f64(op, "h")?,
                };
                let threshold = get_f64(op, "threshold")?;
                let touched = self
                    .doc
                    .find_mut(self.active)
                    .map(|layer| {
                        solarize(&mut layer.grid, rect, threshold);
                        true
                    })
                    .unwrap_or(false);
                if touched {
                    self.record("Solarize", before, before_active)?;
                }
            }
            "dustscratches" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let rect = FilterRect {
                    x: get_f64(op, "x")?,
                    y: get_f64(op, "y")?,
                    w: get_f64(op, "w")?,
                    h: get_f64(op, "h")?,
                };
                let radius = get_f64(op, "radius")?;
                let touched = self
                    .doc
                    .find_mut(self.active)
                    .map(|layer| {
                        dust_scratches(&mut layer.grid, rect, radius, None);
                        true
                    })
                    .unwrap_or(false);
                if touched {
                    self.record("Dust & Scratches", before, before_active)?;
                }
            }
            "medianfilter" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let rect = FilterRect {
                    x: get_f64(op, "x")?,
                    y: get_f64(op, "y")?,
                    w: get_f64(op, "w")?,
                    h: get_f64(op, "h")?,
                };
                let radius = get_f64(op, "radius")?;
                let touched = self
                    .doc
                    .find_mut(self.active)
                    .map(|layer| {
                        median_filter(&mut layer.grid, rect, radius, None);
                        true
                    })
                    .unwrap_or(false);
                if touched {
                    self.record("Median", before, before_active)?;
                }
            }
            "boxblur" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let rect = FilterRect {
                    x: get_f64(op, "x")?,
                    y: get_f64(op, "y")?,
                    w: get_f64(op, "w")?,
                    h: get_f64(op, "h")?,
                };
                let radius = get_f64(op, "radius")?;
                let iterations = get_f64(op, "iterations")? as usize;
                let touched = self
                    .doc
                    .find_mut(self.active)
                    .map(|layer| {
                        box_blur(&mut layer.grid, rect, radius, iterations, None);
                        true
                    })
                    .unwrap_or(false);
                if touched {
                    self.record("Box Blur", before, before_active)?;
                }
            }
            "transform" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let spec = TransformSpec {
                    angle_deg: get_f64(op, "angleDeg")?,
                    scale_x: get_f64(op, "scaleX")?,
                    scale_y: get_f64(op, "scaleY")?,
                    dx: get_f64(op, "dx")?,
                    dy: get_f64(op, "dy")?,
                };
                let touched = self
                    .doc
                    .find_mut(self.active)
                    .map(|layer| {
                        transform_layer(layer, &spec);
                        true
                    })
                    .unwrap_or(false);
                if touched {
                    self.record("Transform", before, before_active)?;
                }
            }
            "full_transform" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let spec = full_spec(op)?;
                let touched = self
                    .doc
                    .find_mut(self.active)
                    .map(|layer| {
                        transform_layer_full(layer, &spec);
                        true
                    })
                    .unwrap_or(false);
                if touched {
                    self.record("Full Transform", before, before_active)?;
                }
            }
            "full_transform_selection" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let spec = full_spec(op)?;
                let mut moved = self
                    .selection
                    .clone()
                    .ok_or_else(|| "runScenario: no selection".to_string())?;
                let touched = self
                    .doc
                    .find_mut(self.active)
                    .map(|layer| core_transform_selection(layer, &mut moved, &spec).is_ok())
                    .unwrap_or(false);
                if touched {
                    self.selection = Some(moved);
                    self.record("Full Transform Selection", before, before_active)?;
                }
            }
            "perspective" => {
                let mut q = [0.0f64; 8];
                let arr = op
                    .get("quad")
                    .and_then(Value::as_array)
                    .ok_or_else(|| "runScenario: quad is required".to_string())?;
                if arr.len() != 4 {
                    return Err("runScenario: quad must have 4 points".to_string());
                }
                for (i, p) in arr.iter().enumerate() {
                    let xy = p
                        .as_array()
                        .ok_or_else(|| "runScenario: quad point must be an array".to_string())?;
                    q[i * 2] = xy.first().and_then(Value::as_f64).unwrap_or(0.0);
                    q[i * 2 + 1] = xy.get(1).and_then(Value::as_f64).unwrap_or(0.0);
                }
                let quad: Quad = [[q[0], q[1]], [q[2], q[3]], [q[4], q[5]], [q[6], q[7]]];
                let width = get_f64(op, "width")? as i64;
                let height = get_f64(op, "height")? as i64;
                let result = perspective_crop(&self.doc, quad, width, height)
                    .map_err(|e| format!("runScenario: perspective: {e}"))?;
                self.doc = result.doc;
                self.active = self.doc.all_layers().last().copied().unwrap_or(self.active);
                self.history = MirrorHistory::new();
            }
            "erase_selection" => {
                let mask = self
                    .selection
                    .as_ref()
                    .ok_or_else(|| "runScenario: no selection".to_string())?;
                let before = self.project_json()?;
                let before_active = self.active_index();
                let layer = self
                    .doc
                    .find_mut(self.active)
                    .ok_or_else(|| "runScenario: erase layer is missing".to_string())?;
                clear_masked(&mut layer.grid, mask);
                self.record("Delete", before, before_active)?;
            }
            "save" => {
                self.saved = Some(self.project_json()?);
                self.history = MirrorHistory::new();
            }
            "load" => {
                let json = self
                    .saved
                    .clone()
                    .ok_or_else(|| "runScenario: no saved project to load".to_string())?;
                let value: Value = serde_json::from_str(&json)
                    .map_err(|e| format!("runScenario: saved project parse: {e}"))?;
                let load = deserialize_project(&value)?;
                self.doc = load.doc;
                self.active = self
                    .doc
                    .all_layers()
                    .last()
                    .copied()
                    .or_else(|| self.doc.all_layers().first().copied())
                    .ok_or_else(|| "runScenario: loaded document has no layers".to_string())?;
                self.history = MirrorHistory::new();
            }
            "trim" => {
                let tolerance = op
                    .get("tolerance")
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
                    .min(255) as u8;
                if let Some(trimmed) = trim_document(&self.doc, tolerance)? {
                    self.doc = trimmed;
                }
                self.active = self
                    .doc
                    .all_layers()
                    .last()
                    .copied()
                    .ok_or_else(|| "runScenario: trimmed document has no layers".to_string())?;
                self.history = MirrorHistory::new();
            }
            "shape" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let spec_value = op
                    .get("spec")
                    .ok_or_else(|| "runScenario: spec is required".to_string())?;
                let kind = spec_value
                    .get("kind")
                    .and_then(Value::as_str)
                    .ok_or_else(|| "runScenario: spec.kind is required".to_string())?;
                let shape_kind: ShapeKind = kind
                    .parse()
                    .map_err(|_| format!("runScenario: unknown shape kind {kind}"))?;
                let num = |key: &str| -> f64 {
                    spec_value.get(key).and_then(Value::as_f64).unwrap_or(0.0)
                };
                let rgb = |key: &str| -> Option<[u8; 3]> {
                    let v = spec_value.get(key)?.as_array()?;
                    Some([
                        v.first()?.as_f64().unwrap_or(0.0) as u8,
                        v.get(1)?.as_f64().unwrap_or(0.0) as u8,
                        v.get(2)?.as_f64().unwrap_or(0.0) as u8,
                    ])
                };
                let mut spec =
                    ShapeSpec::new(shape_kind, num("x0"), num("y0"), num("x1"), num("y1"));
                spec.fill = rgb("fill");
                spec.fill_alpha = spec_value.get("fillAlpha").and_then(Value::as_f64);
                spec.stroke = rgb("stroke");
                spec.stroke_width = spec_value.get("strokeWidth").and_then(Value::as_f64);
                spec.sides = spec_value.get("sides").and_then(Value::as_f64);
                spec.inner_ratio = spec_value.get("innerRatio").and_then(Value::as_f64);
                spec.radius = spec_value.get("radius").and_then(Value::as_f64);
                let layer = self
                    .doc
                    .find_mut(self.active)
                    .ok_or_else(|| "runScenario: shape layer is missing".to_string())?;
                draw_shape(&mut layer.grid, &spec);
                self.record(&format!("Shape {kind}"), before, before_active)?;
            }
            "fill_plane" => {
                let rect = op
                    .get("rect")
                    .ok_or_else(|| "runScenario: rect is required".to_string())?;
                let color = op
                    .get("color")
                    .ok_or_else(|| "runScenario: color is required".to_string())?;
                let num =
                    |v: &Value, k: &str| -> f64 { v.get(k).and_then(Value::as_f64).unwrap_or(0.0) };
                let fill_rect = FillRect {
                    x: num(rect, "x"),
                    y: num(rect, "y"),
                    w: num(rect, "w"),
                    h: num(rect, "h"),
                };
                let fill_color = FillColor {
                    r: num(color, "r"),
                    g: num(color, "g"),
                    b: num(color, "b"),
                    a: num(color, "a"),
                };
                let fill_opts = FillOptions {
                    opacity: op.get("opacity").and_then(Value::as_f64),
                    mask: None,
                    mode: op.get("mode").and_then(Value::as_str),
                };
                let before = self.project_json()?;
                let before_active = self.active_index();
                let layer = self
                    .doc
                    .find_mut(self.active)
                    .ok_or_else(|| "runScenario: fill layer is missing".to_string())?;
                fill_plane(&mut layer.grid, fill_rect, fill_color, fill_opts);
                self.record("Fill", before, before_active)?;
            }
            "move_pixels" => {
                let before = self.project_json()?;
                let before_active = self.active_index();
                let snap = {
                    let layer = self
                        .doc
                        .find(self.active)
                        .ok_or_else(|| "runScenario: move layer is missing".to_string())?;
                    snapshot_grid(&layer.grid)
                };
                let layer = self
                    .doc
                    .find_mut(self.active)
                    .ok_or_else(|| "runScenario: move layer is missing".to_string())?;
                apply_layer_move(
                    &mut layer.grid,
                    &snap,
                    get_f64(op, "dx")? as i64,
                    get_f64(op, "dy")? as i64,
                    None,
                );
                self.record("Nudge", before, before_active)?;
            }
            "psd_roundtrip" => {}
            other => return Err(format!("unknown op {other}")),
        }
        Ok(())
    }
}

impl Backend {
    fn psd_roundtrip(&self) -> Result<String, String> {
        let bytes = document_to_psd(&self.doc)?;
        let imported = psd_to_document(&bytes)?.doc;
        let project: Value = serialize_project(&imported, "case");
        let mut flat = Vec::new();
        if let Some(layers) = project.get("layers").and_then(Value::as_array) {
            flatten_project_layers(layers, 0, &mut flat);
        }
        let layers = flat
            .iter()
            .map(|(depth, layer)| layer_summary(*depth, layer))
            .collect::<Vec<_>>()
            .join("|");
        let pixels = imported.composite()?;
        let hash = hex::encode(Sha256::digest(&pixels));
        Ok(format!(
            "{}x{}:{}:{}",
            imported.width, imported.height, layers, hash
        ))
    }
}

fn at_index(op: &Value) -> Result<i64, String> {
    get_i64(op, "index")
}

fn flatten_project_layers(list: &[Value], depth: usize, out: &mut Vec<(usize, Value)>) {
    for layer in list {
        out.push((depth, layer.clone()));
        if let Some(children) = layer.get("children").and_then(Value::as_array) {
            flatten_project_layers(children, depth + 1, out);
        }
    }
}

fn layer_summary(depth: usize, layer: &Value) -> String {
    let name = layer.get("name").and_then(Value::as_str).unwrap_or("");
    let kind = layer.get("kind").and_then(Value::as_str).unwrap_or("pixel");
    let visible = if layer
        .get("visible")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        1
    } else {
        0
    };
    let locked = if layer
        .get("locked")
        .and_then(Value::as_bool)
        .unwrap_or(false)
    {
        1
    } else {
        0
    };
    let blend = layer.get("blendMode").and_then(Value::as_str).unwrap_or("");
    format!("{depth}:{name}:{kind}:{visible}:{locked}:{blend}")
}

/// Port of `runScenario` (`engine-scenario.ts:187`).
pub fn run_scenario(scenario_json: String) -> Result<String, String> {
    let scenario: Value = serde_json::from_str(&scenario_json)
        .map_err(|e| format!("runScenario: scenario parse: {e}"))?;
    let name = scenario
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("scenario");
    let steps = scenario
        .get("steps")
        .and_then(Value::as_array)
        .ok_or_else(|| "runScenario: steps must be an array".to_string())?;
    let mut backend: Option<Backend> = None;
    let mut lines = vec![format!("GuazzoEngineCases v1 {name}")];

    for (i, op) in steps.iter().enumerate() {
        if backend.is_none() {
            backend = Some(Backend::new(1, 1)?);
        }
        let backend = backend
            .as_mut()
            .ok_or_else(|| "runScenario: backend missing".to_string())?;
        backend.run(op)?;
        let project: Value = serde_json::from_str(&backend.project_json()?)
            .map_err(|e| format!("runScenario: project parse: {e}"))?;
        let mut flat = Vec::new();
        if let Some(layers) = project.get("layers").and_then(Value::as_array) {
            flatten_project_layers(layers, 0, &mut flat);
        }
        let layers = flat
            .iter()
            .map(|(depth, layer)| layer_summary(*depth, layer))
            .collect::<Vec<_>>()
            .join("|");
        let bytes = backend.doc.composite()?;
        let hash = hex::encode(Sha256::digest(&bytes));
        let op_json =
            serde_json::to_string(op).map_err(|e| format!("runScenario: op JSON: {e}"))?;
        let labels = serde_json::to_string(&backend.history.labels())
            .map_err(|e| format!("runScenario: labels JSON: {e}"))?;
        let psd_seg = if op.get("op").and_then(Value::as_str) == Some("psd_roundtrip") {
            format!(" psd={}", backend.psd_roundtrip()?)
        } else {
            String::new()
        };
        lines.push(format!(
            "{:03} {} size={}x{} layers={} active={} hash={hash} history={labels}{psd_seg}",
            i,
            op_json,
            backend.doc.width,
            backend.doc.height,
            layers,
            backend.active_index(),
        ));
    }
    Ok(format!("{}\n", lines.join("\n")))
}
