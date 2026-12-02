//! Experimental WASM front door over `guazzo-core`.
//!
//! One opaque `Engine` handle per document. The JS side never sees Rust data
//! structures: it makes calls, and reads pixels through `composite_into`,
//! which copies into a caller-owned `Uint8Array` exactly once per frame.

use wasm_bindgen::prelude::*;

use guazzo_core::adjust::{apply_adjust_to_grid, apply_simple_adjust_to_grid};
use guazzo_core::bgerase::{background_erase_dab, BgEraseOptions};
use guazzo_core::colourreplace::{replace_colour_dab, ReplaceColourOptions};
use guazzo_core::document::{
    fill_mask_from_selection, paint_mask_dab, set_mask_at, Document, LayerId,
};
use guazzo_core::effects::normalize_layer_effects;
use guazzo_core::fillpattern::normalize_fill_pattern;
use guazzo_core::filter::{apply_filter, FilterKind, FilterOptions as ClassicFilterOptions};
use guazzo_core::filters2::{
    box_blur, clouds, crystallize, dust_scratches, emboss, find_edges, high_pass, lens_flare,
    median_filter, min_max, motion_blur, offset_filter, oil_paint, polar_coordinates, radial_blur,
    ripple, solarize, spherize, trace_contour, twirl, wave, CloudMode, F2Rect as FilterRect,
    MinMaxMode, PolarMode, RadialMode, SpherizeMode,
};
use guazzo_core::flood::{
    erase_region, flood_fill, magic_wand, sample_grid, FloodOptions, RegionOptions, Rgba,
};
use guazzo_core::full_transform::{
    transform_layer_full, transform_selection as core_transform_selection, FullTransformSpec,
    WarpSpec,
};
use guazzo_core::gradient::{fill_gradient, GradColor, GradientKind, GradientSpec, GradientStop};
use guazzo_core::heal::{
    content_aware_fill as core_content_aware_fill, spot_heal, FillOptions as HealOptions,
    Rect4 as HealRect,
};
use guazzo_core::history::{History, HistoryEntry};
use guazzo_core::io::{bytes_to_base64, deserialize_project};
use guazzo_core::magnetic::{snap_to_edges as core_snap_to_edges, Pt as MagneticPt};
use guazzo_core::mask::{clear_masked, PixelMask, SelectionMask};
use guazzo_core::paint::{stamp_dab, DabOptions};
use guazzo_core::patch::patch_from_offset;
use guazzo_core::perspective::{perspective_crop, Quad};
use guazzo_core::plane::{fill_plane, FillColor, FillOptions, FillRect};
use guazzo_core::r#move::{apply_layer_move, snapshot_grid};
use guazzo_core::refine::{refine_selection, RefineOptions};
use guazzo_core::retouch::{
    clone_dab, dodge_burn_dab, focus_dab, red_eye_dab, smudge_dab, sponge_dab, CloneOptions,
    DodgeBurnMode, DodgeBurnOptions, FocusMode, FocusOptions, RedEyeOptions, RetouchDab,
    SmudgeOptions, SpongeMode, SpongeOptions, ToneRange,
};
use guazzo_core::selectops::{
    border_selection, colour_range_selection, contract_selection, expand_selection,
    feather_selection, grow_selection, similar_selection, smooth_selection,
};
use guazzo_core::shapes::{draw_shape, ShapeKind, ShapeSpec};
use guazzo_core::smart::smart_source_from_grid;
use guazzo_core::tiff::decode_tiff as core_decode_tiff;
use guazzo_core::tile::TileGrid;
use guazzo_core::transform::{transform_layer, TransformSpec};

fn js_err(e: impl std::fmt::Display) -> JsValue {
    JsValue::from_str(&e.to_string())
}

fn parse_full_transform(value: &serde_json::Value) -> Result<FullTransformSpec, JsValue> {
    let num = |key: &str, default: f64| -> f64 {
        value
            .get(key)
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(default)
    };
    let arr = |key: &str, len: usize| -> Result<Vec<f64>, JsValue> {
        let Some(a) = value.get(key).and_then(serde_json::Value::as_array) else {
            return Ok(vec![0.0; len]);
        };
        if a.len() != len {
            return Err(js_err(format!("full transform {key} needs {len} numbers")));
        }
        a.iter()
            .map(|v| {
                v.as_f64()
                    .ok_or_else(|| js_err(format!("full transform {key} needs numbers")))
            })
            .collect()
    };
    let warp = value.get("warp");
    let warp_enabled = warp
        .and_then(|w| w.get("enabled"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let warp_grid = warp
        .and_then(|w| w.get("grid"))
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(5) as usize;
    let mut offsets = Vec::new();
    if let Some(list) = warp
        .and_then(|w| w.get("offsets"))
        .and_then(serde_json::Value::as_array)
    {
        for pair in list {
            let a = pair
                .as_array()
                .ok_or_else(|| js_err("warp offsets need pairs"))?;
            if a.len() != 2 {
                return Err(js_err("warp offsets need pairs"));
            }
            let x = a[0]
                .as_f64()
                .ok_or_else(|| js_err("warp offsets need numbers"))?;
            let y = a[1]
                .as_f64()
                .ok_or_else(|| js_err("warp offsets need numbers"))?;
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
            enabled: warp_enabled,
            grid: warp_grid.max(2),
            offsets,
        },
    })
}

#[wasm_bindgen]
pub fn decode_tiff_wasm(bytes: &[u8]) -> Result<String, JsValue> {
    let img = core_decode_tiff(bytes).map_err(js_err)?;
    Ok(serde_json::json!({
        "width": img.width,
        "height": img.height,
        "data": bytes_to_base64(&img.data),
    })
    .to_string())
}

#[wasm_bindgen]
pub struct Engine {
    doc: Document,
    history: History,
    active: LayerId,
    selection: Option<SelectionMask>,
    clip: Option<(i32, i32, Vec<u8>)>,
}

#[wasm_bindgen]
impl Engine {
    #[wasm_bindgen(constructor)]
    pub fn new(width: u32, height: u32) -> Result<Engine, JsValue> {
        let mut doc = Document::new(width as i64, height as i64).map_err(js_err)?;
        let active = doc.add_background("Background");
        Ok(Self {
            doc,
            history: History::default(),
            active,
            selection: None,
            clip: None,
        })
    }

    /// Load a `.guazzo.json` project (the same JSON the browser saves).
    pub fn from_project_json(json: &str) -> Result<Engine, JsValue> {
        let value: serde_json::Value = serde_json::from_str(json).map_err(js_err)?;
        let load = deserialize_project(&value).map_err(js_err)?;
        let active = load.doc.all_layers().last().copied().unwrap_or(0);
        Ok(Self {
            doc: load.doc,
            history: History::default(),
            active,
            selection: None,
            clip: None,
        })
    }

    pub fn width(&self) -> u32 {
        self.doc.width as u32
    }

    pub fn height(&self) -> u32 {
        self.doc.height as u32
    }

    pub fn layer_count(&self) -> u32 {
        self.doc.layer_count() as u32
    }

    pub fn active_layer(&self) -> u32 {
        self.active as u32
    }

    /// Insert an empty group above `ref_id`.
    pub fn new_group_above(&mut self, ref_id: u32, name: &str) -> Result<u32, JsValue> {
        self.group_edit("New Group", |doc| {
            doc.new_group_above(ref_id as LayerId, name)
        })
    }

    /// Wrap `id` in a group.
    pub fn group_layer(&mut self, id: u32, name: &str) -> Result<u32, JsValue> {
        self.group_edit("Group Layers", |doc| doc.group_layer(id as LayerId, name))
    }

    /// Ungroup `id`, returning the new active layer.
    pub fn ungroup(&mut self, id: u32) -> Result<u32, JsValue> {
        self.group_edit("Ungroup", |doc| doc.ungroup(id as LayerId))
    }

    fn group_edit(
        &mut self,
        label: &str,
        apply: impl FnOnce(&mut Document) -> Result<LayerId, String>,
    ) -> Result<u32, JsValue> {
        let before = self.doc.clone();
        let active = apply(&mut self.doc).map_err(js_err)?;
        let after = self.doc.clone();
        self.history.push(HistoryEntry {
            label: label.into(),
            bytes: 0,
            undo: Box::new(move |doc| *doc = before.clone()),
            redo: Box::new(move |doc| *doc = after.clone()),
        });
        self.active = active;
        Ok(active as u32)
    }

    /// Move the active layer up/down among its siblings.
    pub fn move_layer_relative(&mut self, delta: i32) -> Result<u32, JsValue> {
        let before_index = self.layer_index(self.active as u32);
        let before = self.doc.clone();
        self.doc
            .move_layer_relative(self.active, delta as i64)
            .map_err(js_err)?;
        if self.layer_index(self.active as u32) == before_index {
            return Ok(self.active as u32);
        }
        let after = self.doc.clone();
        self.history.push(HistoryEntry {
            label: "Move Layer".into(),
            bytes: 0,
            undo: Box::new(move |doc| *doc = before.clone()),
            redo: Box::new(move |doc| *doc = after.clone()),
        });
        Ok(self.active as u32)
    }

    /// Convert the active layer into a Smart Object, recording one snapshot.
    pub fn convert_to_smart(&mut self) -> Result<bool, JsValue> {
        let name = match self.doc.find(self.active) {
            Some(l) if l.smart.is_none() && l.children.is_empty() && l.text_data.is_none() => {
                l.name.clone()
            }
            _ => return Ok(false),
        };
        let source = match self.doc.find_mut(self.active) {
            Some(l) => match smart_source_from_grid(&l.grid) {
                Some(s) => s,
                None => return Ok(false),
            },
            None => return Ok(false),
        };
        let before = self.doc.clone();
        match self.doc.find_mut(self.active) {
            Some(l) => l.smart = Some(source),
            None => return Ok(false),
        }
        let after = self.doc.clone();
        self.history.push(HistoryEntry {
            label: format!("Convert to Smart Object — {}", name),
            bytes: 0,
            undo: Box::new(move |doc| *doc = before.clone()),
            redo: Box::new(move |doc| *doc = after.clone()),
        });
        Ok(true)
    }

    /// Drop the active layer Smart Object source, recording one snapshot.
    pub fn rasterize_smart(&mut self) -> Result<bool, JsValue> {
        let (name, bytes) = match self.doc.find(self.active) {
            Some(l) => match &l.smart {
                Some(s) => (l.name.clone(), (s.width * s.height * 4) as usize),
                None => return Ok(false),
            },
            None => return Ok(false),
        };
        let before = self.doc.clone();
        match self.doc.find_mut(self.active) {
            Some(l) => l.smart = None,
            None => return Ok(false),
        }
        let after = self.doc.clone();
        self.history.push(HistoryEntry {
            label: format!("Rasterize Smart Object — {}", name),
            bytes: bytes as u64,
            undo: Box::new(move |doc| *doc = before.clone()),
            redo: Box::new(move |doc| *doc = after.clone()),
        });
        Ok(true)
    }
    /// Apply a layer style from a project-JSON effects value, recording one snapshot.
    pub fn set_layer_effects(
        &mut self,
        id: u32,
        effects_json: &str,
        label: &str,
    ) -> Result<(), JsValue> {
        let value: serde_json::Value = serde_json::from_str(effects_json).map_err(js_err)?;
        let effects = normalize_layer_effects(Some(&value));
        self.layer_property(label, |doc| {
            let layer = doc
                .find_mut(id as LayerId)
                .ok_or_else(|| "no such layer".to_string())?;
            layer.effects = effects;
            Ok(())
        })
    }
    /// Set text span metadata on a layer, recording one snapshot.
    pub fn text_meta(&mut self, id: u32, text_json: &str, label: &str) -> Result<(), JsValue> {
        let value: serde_json::Value = serde_json::from_str(text_json).map_err(js_err)?;
        self.layer_property(label, |doc| {
            let layer = doc
                .find_mut(id as LayerId)
                .ok_or_else(|| "text_meta: no such layer".to_string())?;
            layer.text_data = Some(value);
            Ok(())
        })
    }
    /// Create a half-revealed layer mask, bake it into the active layer, and record Apply Layer Mask.
    /// Bake the existing mask of the active layer, recording one snapshot.
    pub fn apply_layer_mask(&mut self, label: &str) -> Result<(), JsValue> {
        let id = self.active;
        self.layer_property(label, |doc| doc.bake_layer_mask(id))
    }

    /// Paint one mask pixel, recording one snapshot.
    pub fn mask_fill_from_selection(
        &mut self,
        hide_outside: bool,
        prior_default: u8,
        label: &str,
    ) -> Result<bool, JsValue> {
        let id = self.active;
        let sel = self.selection.clone();
        if sel.is_none() {
            return Ok(false);
        }
        self.layer_property(label, |doc| {
            let mask = doc
                .attach_mask(id)
                .ok_or_else(|| "mask_fill: no such layer".to_string())?;
            fill_mask_from_selection(mask, sel.as_ref().unwrap(), hide_outside, prior_default);
            Ok(())
        })?;
        Ok(true)
    }

    /// Paint a soft dab into the active layer mask, recording one snapshot.
    #[allow(clippy::too_many_arguments)] // mirrors TypeScript paintMaskDab
    pub fn mask_dab(
        &mut self,
        x: f64,
        y: f64,
        radius: f64,
        hardness: f64,
        alpha: f64,
        value: u8,
        empty: u8,
        label: &str,
    ) -> Result<bool, JsValue> {
        let id = self.active;
        let mut touched = false;
        self.layer_property(label, |doc| {
            let mask = doc
                .attach_mask(id)
                .ok_or_else(|| "mask_dab: no such layer".to_string())?;
            touched = paint_mask_dab(mask, x, y, radius, hardness, alpha, value, empty).is_some();
            Ok(())
        })?;
        Ok(touched)
    }

    pub fn mask_set(&mut self, x: i64, y: i64, value: u8, label: &str) -> Result<(), JsValue> {
        let id = self.active;
        self.layer_property(label, |doc| {
            let mask = doc
                .attach_mask(id)
                .ok_or_else(|| "mask_set: no such layer".to_string())?;
            set_mask_at(mask, x, y, value);
            Ok(())
        })
    }

    pub fn mask_bake(&mut self, label: &str) -> Result<(), JsValue> {
        let id = self.active;
        self.layer_property(label, |doc| {
            let (w, h) = (doc.width, doc.height);
            let layer = doc
                .find_mut(id)
                .ok_or_else(|| "mask_bake: no active layer".to_string())?;
            let mut mask = TileGrid::new(w, h).map_err(|_| "mask_bake: bad dims".to_string())?;
            for y in 0..h {
                for x in 0..w {
                    set_mask_at(&mut mask, x, y, if x < w / 2 { 255 } else { 0 });
                }
            }
            layer.mask = Some(mask);
            layer.mask_hide = Some(false);
            doc.bake_layer_mask(id)
        })
    }

    /// Show or hide a layer, recording one document snapshot.
    pub fn set_layer_visible(&mut self, id: u32, visible: bool) -> Result<(), JsValue> {
        self.layer_property("Show Layer", |doc| {
            doc.set_layer_visible(id as LayerId, visible)
        })
    }

    /// Lock or unlock a layer, recording one document snapshot.
    pub fn set_layer_locked(&mut self, id: u32, locked: bool) -> Result<(), JsValue> {
        self.layer_property("Lock Layer", |doc| {
            doc.set_layer_locked(id as LayerId, locked)
        })
    }

    /// Change a layer's blend mode, recording one document snapshot.
    pub fn set_layer_blend(&mut self, id: u32, mode: &str, label: &str) -> Result<(), JsValue> {
        self.layer_property(label, |doc| doc.set_layer_blend(id as LayerId, mode))
    }

    /// Rename a layer, recording one document snapshot.
    pub fn rename_layer(&mut self, id: u32, name: &str, label: &str) -> Result<(), JsValue> {
        self.layer_property(label, |doc| doc.set_layer_name(id as LayerId, name))
    }

    /// Change a layer's opacity (0..1), recording one document snapshot.
    pub fn set_layer_opacity(&mut self, id: u32, opacity: f64, label: &str) -> Result<(), JsValue> {
        self.layer_property(label, |doc| {
            let layer = doc
                .find_mut(id as LayerId)
                .ok_or_else(|| "no such layer".to_string())?;
            layer.opacity = opacity.clamp(0.0, 1.0);
            Ok(())
        })
    }

    fn layer_property(
        &mut self,
        label: &str,
        apply: impl FnOnce(&mut Document) -> Result<(), String>,
    ) -> Result<(), JsValue> {
        let before = self.doc.clone();
        apply(&mut self.doc).map_err(js_err)?;
        let after = self.doc.clone();
        self.history.push(HistoryEntry {
            label: label.into(),
            bytes: 0,
            undo: Box::new(move |doc| *doc = before.clone()),
            redo: Box::new(move |doc| *doc = after.clone()),
        });
        Ok(())
    }

    /// Delete a layer (or subtree), returning the layer that becomes active.
    pub fn delete_layer(&mut self, id: u32) -> Result<u32, JsValue> {
        let before = self.doc.clone();
        let active = self.doc.delete_layer(id as LayerId).map_err(js_err)?;
        let after = self.doc.clone();
        self.history.push(HistoryEntry {
            label: "Delete Layer".into(),
            bytes: 0,
            undo: Box::new(move |doc| *doc = before.clone()),
            redo: Box::new(move |doc| *doc = after.clone()),
        });
        self.active = active;
        Ok(active as u32)
    }

    /// Add a pixel layer directly above `ref_id`, inside its group if needed.
    pub fn add_layer_above(&mut self, ref_id: u32, name: &str) -> Result<u32, JsValue> {
        let before = self.doc.clone();
        let id = self
            .doc
            .add_layer_above(ref_id as LayerId, name)
            .map_err(js_err)?;
        let after = self.doc.clone();
        self.history.push(HistoryEntry {
            label: "Add Layer".into(),
            bytes: 0,
            undo: Box::new(move |doc| *doc = before.clone()),
            redo: Box::new(move |doc| *doc = after.clone()),
        });
        self.active = id;
        Ok(id as u32)
    }

    /// Flat index of a layer (bottom-first, children after their group), or -1.
    pub fn layer_index(&self, id: u32) -> i32 {
        self.doc
            .all_layers()
            .iter()
            .position(|&layer| layer == id as LayerId)
            .map(|at| at as i32)
            .unwrap_or(-1)
    }

    pub fn set_active_layer(&mut self, id: u32) -> bool {
        if self.doc.find(id as LayerId).is_some() {
            self.active = id as LayerId;
            true
        } else {
            false
        }
    }

    pub fn add_layer(&mut self, name: &str) -> u32 {
        let id = self
            .doc
            .add_layer(if name.is_empty() { "Layer" } else { name });
        self.active = id;
        id as u32
    }

    /// Import a TIFF at (x,y) into the active layer with a TIFF Import history entry.
    pub fn tiff_import(&mut self, x: i32, y: i32, tiff_bytes: &[u8]) -> Result<(), JsValue> {
        let img = core_decode_tiff(tiff_bytes).map_err(js_err)?;
        let before = self.doc.clone();
        match self.doc.find_mut(self.active) {
            Some(layer) => layer
                .grid
                .write_rect(
                    x as i64,
                    y as i64,
                    img.width as i64,
                    img.height as i64,
                    &img.data,
                )
                .map_err(js_err)?,
            None => return Err(js_err("engine: unknown active layer")),
        }
        let after = self.doc.clone();
        self.history.push(HistoryEntry {
            label: "TIFF Import".into(),
            bytes: 0,
            undo: Box::new(move |doc| *doc = before.clone()),
            redo: Box::new(move |doc| *doc = after.clone()),
        });
        Ok(())
    }

    pub fn fill_rect(
        &mut self,
        layer: u32,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        rgba: &[u8],
    ) -> Result<(), JsValue> {
        let before = self.doc.clone();
        let Some(l) = self.doc.find_mut(layer as LayerId) else {
            return Err(js_err("engine: unknown layer"));
        };
        l.grid
            .write_rect(x as i64, y as i64, width as i64, height as i64, rgba)
            .map_err(js_err)?;
        let after = self.doc.clone();
        self.history.push(HistoryEntry {
            label: "Fill".into(),
            bytes: 0,
            undo: Box::new(move |doc| *doc = before.clone()),
            redo: Box::new(move |doc| *doc = after.clone()),
        });
        Ok(())
    }

    /// Stamp one hard brush dab into the active layer (brush/eraser tool path).
    /// Returns whether any pixel changed; a change is undoable as `Paint`.
    pub fn dab(
        &mut self,
        x: f64,
        y: f64,
        radius: f64,
        color: &[u8],
        mode: &str,
        hard: bool,
    ) -> Result<bool, JsValue> {
        if color.len() < 3 {
            return Err(js_err("engine: dab colour needs three bytes"));
        }
        let before = self.doc.clone();
        let mut rgb = [0u8; 3];
        rgb.copy_from_slice(&color[..3]);
        let mut opts = DabOptions::new(x, y, radius, rgb, mode);
        opts.hardness = 1.0;
        opts.alpha = 1.0;
        opts.hard = hard;
        let touched = match self.doc.find_mut(self.active) {
            Some(layer) => stamp_dab(&mut layer.grid, &opts, None).is_some(),
            None => return Err(js_err("engine: unknown active layer")),
        };
        if touched {
            let after = self.doc.clone();
            self.history.push(HistoryEntry {
                label: "Paint".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: Box::new(move |doc| *doc = after.clone()),
            });
        }
        Ok(touched)
    }

    /// Pattern Stamp: one hard dab whose colour comes from a procedural pattern.
    /// Returns whether any pixel changed; a change is undoable as `Pattern Stamp`.
    pub fn pattern_dab(
        &mut self,
        x: f64,
        y: f64,
        radius: f64,
        hardness: f64,
        pattern_json: &str,
        scale: f64,
    ) -> Result<bool, JsValue> {
        let value: serde_json::Value = serde_json::from_str(pattern_json)
            .map_err(|e| js_err(format!("engine: bad pattern: {e}")))?;
        let pattern = normalize_fill_pattern(Some(&value));
        let before = self.doc.clone();
        let mut opts = DabOptions::new(x, y, radius, [0, 0, 0], "normal");
        opts.hardness = hardness;
        opts.alpha = 1.0;
        opts.pattern = Some(&pattern);
        opts.pattern_scale = if scale > 0.0 { scale } else { 1.0 };
        let touched = match self.doc.find_mut(self.active) {
            Some(layer) => stamp_dab(&mut layer.grid, &opts, None).is_some(),
            None => return Err(js_err("engine: unknown active layer")),
        };
        if touched {
            let after = self.doc.clone();
            self.history.push(HistoryEntry {
                label: "Pattern Stamp".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: Box::new(move |doc| *doc = after.clone()),
            });
        }
        Ok(touched)
    }

    /// Background Eraser: erase pixels matching the sampled colour under one dab.
    /// Returns whether any pixel changed; a change is undoable as Background Erase.
    pub fn background_erase(
        &mut self,
        x: f64,
        y: f64,
        radius: f64,
        hardness: f64,
        target: &[u8],
        tolerance: f64,
    ) -> Result<bool, JsValue> {
        if target.len() < 3 {
            return Err(js_err("engine: background erase needs three target bytes"));
        }
        let mut rgb = [0u8; 3];
        rgb.copy_from_slice(&target[..3]);
        let opts = BgEraseOptions {
            radius,
            hardness,
            target: rgb,
            tolerance,
            clip: None,
            mask: None,
        };
        let before = self.doc.clone();
        let touched = match self.doc.find_mut(self.active) {
            Some(layer) => background_erase_dab(&mut layer.grid, x, y, opts).is_some(),
            None => return Err(js_err("engine: unknown active layer")),
        };
        if touched {
            let after = self.doc.clone();
            self.history.push(HistoryEntry {
                label: "Background Erase".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: Box::new(move |doc| *doc = after.clone()),
            });
        }
        Ok(touched)
    }

    /// Red Eye brush: neutralise the red channel inside one dab.
    /// Returns whether any pixel changed; a change is undoable as Red Eye.
    pub fn red_eye(
        &mut self,
        x: f64,
        y: f64,
        radius: f64,
        hardness: f64,
        darken: f64,
    ) -> Result<bool, JsValue> {
        let dab = RetouchDab::new(x, y, radius, hardness);
        let opts = RedEyeOptions { dab, darken };
        let before = self.doc.clone();
        let touched = match self.doc.find_mut(self.active) {
            Some(layer) => red_eye_dab(&mut layer.grid, opts).is_some(),
            None => return Err(js_err("engine: unknown active layer")),
        };
        if touched {
            let after = self.doc.clone();
            self.history.push(HistoryEntry {
                label: "Red Eye".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: Box::new(move |doc| *doc = after.clone()),
            });
        }
        Ok(touched)
    }

    /// Dodge / Burn brush: lighten or darken pixels gated by tonal range.
    /// `options` is JSON: {"mode":"dodge"|"burn","range":"shadows"|"midtones"|"highlights"}.
    pub fn dodge_burn(
        &mut self,
        x: f64,
        y: f64,
        radius: f64,
        hardness: f64,
        amount: f64,
        options: &str,
    ) -> Result<bool, JsValue> {
        let v: serde_json::Value = serde_json::from_str(options)
            .map_err(|e| js_err(format!("dodge/burn options: {e}")))?;
        let mode = match v
            .get("mode")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("dodge")
        {
            "burn" => DodgeBurnMode::Burn,
            _ => DodgeBurnMode::Dodge,
        };
        let range = match v
            .get("range")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("midtones")
        {
            "shadows" => ToneRange::Shadows,
            "highlights" => ToneRange::Highlights,
            _ => ToneRange::Midtones,
        };
        let opts = DodgeBurnOptions {
            dab: RetouchDab::new(x, y, radius, hardness),
            amount,
            mode,
            range,
        };
        let before = self.doc.clone();
        let touched = match self.doc.find_mut(self.active) {
            Some(layer) => dodge_burn_dab(&mut layer.grid, opts).is_some(),
            None => return Err(js_err("engine: unknown active layer")),
        };
        if touched {
            let after = self.doc.clone();
            self.history.push(HistoryEntry {
                label: "Dodge / Burn".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: Box::new(move |doc| *doc = after.clone()),
            });
        }
        Ok(touched)
    }

    /// Sponge brush: push colour away from / toward grey.
    /// `options` is JSON: {"mode":"saturate"|"desaturate","vibrance":bool}.
    pub fn sponge(
        &mut self,
        x: f64,
        y: f64,
        radius: f64,
        hardness: f64,
        amount: f64,
        options: &str,
    ) -> Result<bool, JsValue> {
        let v: serde_json::Value =
            serde_json::from_str(options).map_err(|e| js_err(format!("sponge options: {e}")))?;
        let mode = match v
            .get("mode")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("saturate")
        {
            "desaturate" => SpongeMode::Desaturate,
            _ => SpongeMode::Saturate,
        };
        let vibrance = v
            .get("vibrance")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let opts = SpongeOptions {
            dab: RetouchDab::new(x, y, radius, hardness),
            amount,
            mode,
            vibrance,
        };
        let before = self.doc.clone();
        let touched = match self.doc.find_mut(self.active) {
            Some(layer) => sponge_dab(&mut layer.grid, opts).is_some(),
            None => return Err(js_err("engine: unknown active layer")),
        };
        if touched {
            let after = self.doc.clone();
            self.history.push(HistoryEntry {
                label: "Sponge".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: Box::new(move |doc| *doc = after.clone()),
            });
        }
        Ok(touched)
    }

    /// Focus tool: local 3x3 blur or sharpen on the active layer.
    /// `options` is JSON: {"mode":"blur"|"sharpen"}.
    pub fn focus(
        &mut self,
        x: f64,
        y: f64,
        radius: f64,
        hardness: f64,
        strength: f64,
        options: &str,
    ) -> Result<bool, JsValue> {
        let v: serde_json::Value =
            serde_json::from_str(options).map_err(|e| js_err(format!("focus options: {e}")))?;
        let mode = match v
            .get("mode")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("blur")
        {
            "sharpen" => FocusMode::Sharpen,
            _ => FocusMode::Blur,
        };
        let opts = FocusOptions {
            dab: RetouchDab::new(x, y, radius, hardness),
            strength,
            mode,
        };
        let before = self.doc.clone();
        let touched = match self.doc.find_mut(self.active) {
            Some(layer) => focus_dab(&mut layer.grid, opts).is_some(),
            None => return Err(js_err("engine: unknown active layer")),
        };
        if touched {
            let after = self.doc.clone();
            self.history.push(HistoryEntry {
                label: "Focus".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: Box::new(move |doc| *doc = after.clone()),
            });
        }
        Ok(touched)
    }
    /// Smudge brush: pull pixels from the previous stroke position.
    /// `options` is JSON: {"fromX":number,"fromY":number,"strength":number}.
    pub fn smudge(
        &mut self,
        x: f64,
        y: f64,
        radius: f64,
        hardness: f64,
        options: &str,
    ) -> Result<bool, JsValue> {
        let v: serde_json::Value =
            serde_json::from_str(options).map_err(|e| js_err(format!("smudge options: {e}")))?;
        let num = |key: &str| -> Result<f64, JsValue> {
            v.get(key)
                .and_then(serde_json::Value::as_f64)
                .ok_or_else(|| js_err(format!("smudge: missing {key}")))
        };
        let opts = SmudgeOptions {
            dab: RetouchDab::new(x, y, radius, hardness),
            from_x: num("fromX")?,
            from_y: num("fromY")?,
            strength: num("strength")?,
        };
        let before = self.doc.clone();
        let touched = match self.doc.find_mut(self.active) {
            Some(layer) => smudge_dab(&mut layer.grid, opts).is_some(),
            None => return Err(js_err("engine: unknown active layer")),
        };
        if touched {
            let after = self.doc.clone();
            self.history.push(HistoryEntry {
                label: "Smudge".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: Box::new(move |doc| *doc = after.clone()),
            });
        }
        Ok(touched)
    }

    /// Clone Stamp brush: copy pixels from the sampled offset.
    #[expect(
        clippy::too_many_arguments,
        reason = "wasm-bindgen cannot bundle clone arguments"
    )]
    pub fn clone_stamp(
        &mut self,
        x: f64,
        y: f64,
        radius: f64,
        hardness: f64,
        offset_x: i32,
        offset_y: i32,
        alpha: f64,
    ) -> Result<bool, JsValue> {
        let opts = CloneOptions {
            dab: RetouchDab::new(x, y, radius, hardness),
            offset_x: offset_x as i64,
            offset_y: offset_y as i64,
            alpha,
        };
        let before = self.doc.clone();
        let touched = match self.doc.find_mut(self.active) {
            Some(layer) => clone_dab(&mut layer.grid, opts).is_some(),
            None => return Err(js_err("engine: unknown active layer")),
        };
        if touched {
            let after = self.doc.clone();
            self.history.push(HistoryEntry {
                label: "Clone".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: Box::new(move |doc| *doc = after.clone()),
            });
        }
        Ok(touched)
    }

    /// Colour Replacement brush: replace the target colour in the active layer.
    /// Returns whether any pixel changed; a change is undoable as Replace Colour.
    #[expect(
        clippy::too_many_arguments,
        reason = "wasm-bindgen cannot bundle colour arguments"
    )]
    pub fn colour_replace(
        &mut self,
        x: f64,
        y: f64,
        radius: f64,
        hardness: f64,
        target: &[u8],
        colour: &[u8],
        tolerance: f64,
    ) -> Result<bool, JsValue> {
        if target.len() < 3 || colour.len() < 3 {
            return Err(js_err(
                "engine: colour replace needs three bytes per colour",
            ));
        }
        let mut target_rgb = [0u8; 3];
        target_rgb.copy_from_slice(&target[..3]);
        let mut colour_rgb = [0u8; 3];
        colour_rgb.copy_from_slice(&colour[..3]);
        let opts = ReplaceColourOptions {
            radius,
            hardness,
            target: target_rgb,
            tolerance,
            colour: colour_rgb,
            clip: None,
            mask: None,
        };
        let before = self.doc.clone();
        let touched = match self.doc.find_mut(self.active) {
            Some(layer) => replace_colour_dab(&mut layer.grid, x, y, opts).is_some(),
            None => return Err(js_err("engine: unknown active layer")),
        };
        if touched {
            let after = self.doc.clone();
            self.history.push(HistoryEntry {
                label: "Replace Colour".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: Box::new(move |doc| *doc = after.clone()),
            });
        }
        Ok(touched)
    }
    /// Paint Bucket: flood the region similar to (x, y) with an RGBA colour.
    /// Returns whether any pixel changed; a change is undoable as `Paint Bucket`.
    pub fn flood(
        &mut self,
        x: f64,
        y: f64,
        color: &[u8],
        tolerance: f64,
        contiguous: bool,
    ) -> Result<bool, JsValue> {
        if color.len() < 4 {
            return Err(js_err("engine: flood colour needs four bytes"));
        }
        let rgba = Rgba {
            r: color[0],
            g: color[1],
            b: color[2],
            a: color[3],
        };
        let before = self.doc.clone();
        let touched = match self.doc.find_mut(self.active) {
            Some(layer) => flood_fill(
                &mut layer.grid,
                x as i64,
                y as i64,
                rgba,
                FloodOptions {
                    tolerance: Some(tolerance as i64),
                    contiguous: Some(contiguous),
                    mask: None,
                },
            )
            .is_some(),
            None => return Err(js_err("engine: unknown active layer")),
        };
        if touched {
            let after = self.doc.clone();
            self.history.push(HistoryEntry {
                label: "Paint Bucket".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: Box::new(move |doc| *doc = after.clone()),
            });
        }
        Ok(touched)
    }

    /// Magic Wand: select the region similar to (x, y) for Delete-under-selection.
    /// Returns whether a region was found.
    /// Paint a linear or radial gradient into the active layer.
    /// The spec is the same JSON shape as the TypeScript `GradientSpec`.
    /// Draw a vector shape on the active layer; undoable as `Shape <kind>`.
    pub fn shape(&mut self, spec_json: &str) -> Result<bool, JsValue> {
        let v: serde_json::Value =
            serde_json::from_str(spec_json).map_err(|e| js_err(format!("shape spec: {e}")))?;
        let kind: ShapeKind = v
            .get("kind")
            .and_then(|k| k.as_str())
            .ok_or_else(|| js_err("shape spec: kind is required"))?
            .parse()
            .map_err(|_| js_err("shape spec: unknown kind"))?;
        let num = |key: &str| -> f64 { v.get(key).and_then(|x| x.as_f64()).unwrap_or(0.0) };
        let rgb = |key: &str| -> Option<[u8; 3]> {
            let a = v.get(key)?.as_array()?;
            Some([
                a.first()?.as_f64().unwrap_or(0.0) as u8,
                a.get(1)?.as_f64().unwrap_or(0.0) as u8,
                a.get(2)?.as_f64().unwrap_or(0.0) as u8,
            ])
        };
        let label = format!("Shape {}", kind.as_str());
        let mut spec = ShapeSpec::new(kind, num("x0"), num("y0"), num("x1"), num("y1"));
        spec.fill = rgb("fill");
        spec.fill_alpha = v.get("fillAlpha").and_then(|x| x.as_f64());
        spec.stroke = rgb("stroke");
        spec.stroke_width = v.get("strokeWidth").and_then(|x| x.as_f64());
        spec.sides = v.get("sides").and_then(|x| x.as_f64());
        spec.inner_ratio = v.get("innerRatio").and_then(|x| x.as_f64());
        spec.radius = v.get("radius").and_then(|x| x.as_f64());
        let before = self.doc.clone();
        let touched = self
            .doc
            .find_mut(self.active)
            .map(|layer| draw_shape(&mut layer.grid, &spec).is_some())
            .unwrap_or(false);
        if touched {
            self.history.push(HistoryEntry {
                label,
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: {
                    let after = self.doc.clone();
                    Box::new(move |doc| *doc = after.clone())
                },
            });
        }
        Ok(touched)
    }

    pub fn gradient(
        &mut self,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        spec_json: &str,
    ) -> Result<(), JsValue> {
        let spec_value: serde_json::Value = serde_json::from_str(spec_json)
            .map_err(|e| js_err(format!("engine: bad gradient spec: {e}")))?;
        let kind = match spec_value
            .get("kind")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("linear")
        {
            "radial" => GradientKind::Radial,
            _ => GradientKind::Linear,
        };
        let stop = |key: &str| -> Result<GradientStop, JsValue> {
            let stop = spec_value
                .get(key)
                .ok_or_else(|| js_err(format!("engine: gradient {key} missing")))?;
            let c = stop
                .get("c")
                .ok_or_else(|| js_err(format!("engine: gradient {key}.c missing")))?;
            let num = |field: &str| -> f64 {
                c.get(field)
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0)
            };
            Ok(GradientStop {
                x: stop
                    .get("x")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0),
                y: stop
                    .get("y")
                    .and_then(serde_json::Value::as_f64)
                    .unwrap_or(0.0),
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
        let before = self.doc.clone();
        match self.doc.find_mut(self.active) {
            Some(layer) => fill_gradient(&mut layer.grid, x, y, w, h, &spec, None),
            None => return Err(js_err("engine: unknown active layer")),
        }
        let after = self.doc.clone();
        self.history.push(HistoryEntry {
            label: format!(
                "Gradient {}",
                if kind == GradientKind::Radial {
                    "radial"
                } else {
                    "linear"
                }
            ),
            bytes: 0,
            undo: Box::new(move |doc| *doc = before.clone()),
            redo: Box::new(move |doc| *doc = after.clone()),
        });
        Ok(())
    }

    /// Magic Eraser: erase the wand region, clipped to the current selection.
    /// Returns whether any pixel changed; a change is undoable as `Magic Eraser`.
    pub fn magic_erase(
        &mut self,
        x: f64,
        y: f64,
        tolerance: f64,
        contiguous: bool,
        antialias: bool,
    ) -> Result<bool, JsValue> {
        let (px, w, h) = {
            let layer = self
                .doc
                .find(self.active)
                .ok_or_else(|| js_err("engine: unknown active layer"))?;
            (
                sample_grid(&layer.grid, self.doc.width, self.doc.height)?,
                self.doc.width,
                self.doc.height,
            )
        };
        let before = self.doc.clone();
        let mask = self.selection.clone();
        let mask_ref = mask.as_ref().map(|s| s as &dyn PixelMask);
        let touched = match self.doc.find_mut(self.active) {
            Some(layer) => {
                erase_region(
                    &mut layer.grid,
                    &px,
                    w,
                    h,
                    x as i64,
                    y as i64,
                    FloodOptions {
                        tolerance: Some(tolerance as i64),
                        contiguous: Some(contiguous),
                        mask: mask_ref,
                    },
                    antialias,
                ) > 0
            }
            None => return Err(js_err("engine: unknown active layer")),
        };
        if touched {
            let after = self.doc.clone();
            self.history.push(HistoryEntry {
                label: "Magic Eraser".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: Box::new(move |doc| *doc = after.clone()),
            });
        }
        Ok(touched)
    }

    pub fn magic_wand(
        &mut self,
        x: f64,
        y: f64,
        tolerance: f64,
        contiguous: bool,
        antialias: bool,
    ) -> Result<bool, JsValue> {
        let (px, w, h) = {
            let layer = self
                .doc
                .find(self.active)
                .ok_or_else(|| js_err("engine: unknown active layer"))?;
            (
                sample_grid(&layer.grid, self.doc.width, self.doc.height)?,
                self.doc.width,
                self.doc.height,
            )
        };
        match magic_wand(
            &px,
            w,
            h,
            x as i64,
            y as i64,
            RegionOptions {
                tolerance: Some(tolerance as i64),
                contiguous: Some(contiguous),
            },
            antialias,
        ) {
            Some((mask, _)) => {
                self.selection = Some(mask);
                Ok(true)
            }
            None => Ok(false),
        }
    }

    /// Quick Selection: union or subtract the wand region into the stored selection.
    pub fn quick_select(
        &mut self,
        x: f64,
        y: f64,
        tolerance: f64,
        mode: &str,
    ) -> Result<bool, JsValue> {
        let (px, w, h) = {
            let layer = self
                .doc
                .find(self.active)
                .ok_or_else(|| js_err("engine: unknown active layer"))?;
            (
                sample_grid(&layer.grid, self.doc.width, self.doc.height)?,
                self.doc.width,
                self.doc.height,
            )
        };
        let found = magic_wand(
            &px,
            w,
            h,
            x as i64,
            y as i64,
            RegionOptions {
                tolerance: Some(tolerance as i64),
                contiguous: Some(true),
            },
            true,
        )
        .ok_or_else(|| js_err("quickselect: nothing selected"))?;
        let region = found.0;
        let box_rect = found.1;
        if self.selection.is_none() {
            self.selection = Some(SelectionMask::new(w, h));
        }
        let mask = self
            .selection
            .as_mut()
            .ok_or_else(|| js_err("engine: no selection"))?;
        let subtract = mode == "subtract";
        for yy in box_rect.y..box_rect.y + box_rect.h {
            for xx in box_rect.x..box_rect.x + box_rect.w {
                let alpha = region.alpha_at(xx, yy);
                if alpha == 0 {
                    continue;
                }
                let prev = mask.alpha_at(xx, yy);
                if subtract {
                    if prev > 0 {
                        mask.set_alpha(xx, yy, prev.saturating_sub(alpha));
                    }
                } else if alpha > prev {
                    mask.set_alpha(xx, yy, alpha);
                }
            }
        }
        Ok(true)
    }

    fn copy_pixels(
        &self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        merged: bool,
    ) -> Result<Vec<u8>, JsValue> {
        if w <= 0 || h <= 0 {
            return Err(js_err("clipboard: empty rect"));
        }
        let mut data = if merged {
            self.doc
                .composite_rect(x as i64, y as i64, w as i64, h as i64)
                .map_err(js_err)?
        } else {
            let layer = self
                .doc
                .find(self.active)
                .ok_or_else(|| js_err("clipboard: no active layer"))?;
            let mut out = vec![0u8; (w as usize) * (h as usize) * 4];
            layer
                .grid
                .read_rect(x as i64, y as i64, w as i64, h as i64, &mut out)
                .map_err(js_err)?;
            out
        };
        if let Some(mask) = &self.selection {
            for py in 0..h {
                for px in 0..w {
                    let cov = mask.alpha_at(x as i64 + px as i64, y as i64 + py as i64);
                    if cov == 255 {
                        continue;
                    }
                    let at = (py as usize * w as usize + px as usize) * 4 + 3;
                    data[at] = ((data[at] as u16 * cov as u16) / 255) as u8;
                }
            }
        }
        Ok(data)
    }

    /// Copy the active layer (or the composite) into the internal clipboard.
    pub fn clipboard_copy(
        &mut self,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
        merged: bool,
    ) -> Result<(), JsValue> {
        let data = self.copy_pixels(x, y, w, h, merged)?;
        self.clip = Some((w, h, data));
        Ok(())
    }

    /// Copy then clear the selection; one undoable Cut step.
    pub fn clipboard_cut(&mut self, x: i32, y: i32, w: i32, h: i32) -> Result<(), JsValue> {
        let data = self.copy_pixels(x, y, w, h, false)?;
        self.clip = Some((w, h, data));
        let before = self.doc.clone();
        if let Some(mask) = self.selection.clone() {
            let layer = self
                .doc
                .find_mut(self.active)
                .ok_or_else(|| js_err("clipboard: no active layer"))?;
            clear_masked(&mut layer.grid, &mask);
        } else {
            let layer = self
                .doc
                .find_mut(self.active)
                .ok_or_else(|| js_err("clipboard: no active layer"))?;
            layer
                .grid
                .fill_rect(x as i64, y as i64, w as i64, h as i64, [0, 0, 0, 0]);
        }
        let after = self.doc.clone();
        self.history.push(HistoryEntry {
            label: "Cut".into(),
            bytes: 0,
            undo: Box::new(move |doc| *doc = before.clone()),
            redo: Box::new(move |doc| *doc = after.clone()),
        });
        Ok(())
    }

    /// Paste the clipboard as a centred new layer; one undoable Add Layer step.
    pub fn clipboard_paste(&mut self) -> Result<(), JsValue> {
        let (cw, ch, data) = self
            .clip
            .clone()
            .ok_or_else(|| js_err("clipboard: nothing to paste"))?;
        let w = cw.min(self.doc.width as i32);
        let h = ch.min(self.doc.height as i32);
        if w <= 0 || h <= 0 {
            return Err(js_err("clipboard: empty paste"));
        }
        let x = (self.doc.width as i32 - w) / 2;
        let y = (self.doc.height as i32 - h) / 2;
        let sx = (cw - w).max(0) / 2;
        let sy = (ch - h).max(0) / 2;
        let mut cropped = vec![0u8; (w as usize) * (h as usize) * 4];
        for py in 0..h {
            for px in 0..w {
                let src = ((sy + py) as usize * cw as usize + (sx + px) as usize) * 4;
                let dst = (py as usize * w as usize + px as usize) * 4;
                cropped[dst..dst + 4].copy_from_slice(&data[src..src + 4]);
            }
        }
        let before = self.doc.clone();
        let name = format!("Pasted {} × {}", cw, ch);
        let id = self.doc.add_layer(&name);
        let layer = self
            .doc
            .find_mut(id)
            .ok_or_else(|| js_err("clipboard: paste layer lost"))?;
        layer
            .grid
            .write_rect(x as i64, y as i64, w as i64, h as i64, &cropped)
            .map_err(js_err)?;
        let after = self.doc.clone();
        self.history.push(HistoryEntry {
            label: "Add Layer".into(),
            bytes: 0,
            undo: Box::new(move |doc| *doc = before.clone()),
            redo: Box::new(move |doc| *doc = after.clone()),
        });
        self.active = id;
        Ok(())
    }

    /// Full-canvas selection coverage (0..255) for the browser Magic Wand route.
    pub fn selection_alpha(&self) -> Vec<u8> {
        let w = self.doc.width.max(0) as usize;
        let h = self.doc.height.max(0) as usize;
        let mut out = vec![0u8; w * h];
        if let Some(mask) = &self.selection {
            for y in 0..h {
                for x in 0..w {
                    out[y * w + x] = mask.alpha_at(x as i64, y as i64);
                }
            }
        }
        out
    }

    /// Load full-canvas selection coverage (0..255) from the browser.
    pub fn set_selection_alpha(&mut self, alpha: Vec<u8>) -> Result<(), JsValue> {
        let w = self.doc.width.max(0);
        let h = self.doc.height.max(0);
        if alpha.len() != (w * h) as usize {
            return Err(js_err("selection coverage has the wrong length"));
        }
        let mut mask = SelectionMask::new(self.doc.width, self.doc.height);
        for y in 0..h {
            for x in 0..w {
                let a = alpha[(y * w + x) as usize];
                if a != 0 {
                    mask.set_alpha(x, y, a);
                }
            }
        }
        self.selection = Some(mask);
        Ok(())
    }

    /// Paint one hard circular selection dab for Quick Mask; selection is session state, so no history entry.
    pub fn selection_dab(&mut self, x: f64, y: f64, radius: f64, target: u8) {
        let Some(sel) = self.selection.as_mut() else {
            return;
        };
        let w = sel.width();
        let h = sel.height();
        let lim = radius.round() as i64;
        for yy in -lim..=lim {
            for xx in -lim..=lim {
                if (xx as f64) * (xx as f64) + (yy as f64) * (yy as f64) > radius * radius {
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
    /// Snap rough lasso points onto the strongest nearby edge.
    pub fn magnetic_snap(
        &self,
        pixels: Vec<u8>,
        points: Vec<f64>,
        radius: f64,
    ) -> Result<Vec<f64>, JsValue> {
        let w = self.doc.width.max(0) as usize;
        let h = self.doc.height.max(0) as usize;
        if pixels.len() != w * h * 4 {
            return Err(js_err("magnetic_snap: pixel buffer size mismatch"));
        }
        if points.len() % 2 != 0 {
            return Err(js_err("magnetic_snap: points must be x,y pairs"));
        }
        let pts: Vec<MagneticPt> = points
            .chunks_exact(2)
            .map(|pair| MagneticPt {
                x: pair[0],
                y: pair[1],
            })
            .collect();
        let snapped = core_snap_to_edges(&pixels, self.doc.width, self.doc.height, &pts, radius);
        Ok(snapped.into_iter().flat_map(|p| [p.x, p.y]).collect())
    }

    /// Invert the stored selection coverage inside the document (Select > Inverse).
    pub fn invert_selection(&mut self) -> Result<(), JsValue> {
        let mut mask = self
            .selection
            .take()
            .ok_or_else(|| js_err("no selection"))?;
        mask.invert();
        self.selection = Some(mask);
        Ok(())
    }

    /// Border the stored selection by `width` pixels (Select > Modify).
    pub fn border_selection(&mut self, width: f64) -> Result<(), JsValue> {
        let mask = self
            .selection
            .take()
            .ok_or_else(|| js_err("no selection"))?;
        self.selection = Some(border_selection(&mask, width));
        Ok(())
    }

    /// Feather the stored selection by `radius` pixels (Select > Modify).
    pub fn feather_selection(&mut self, radius: f64) -> Result<(), JsValue> {
        let mask = self
            .selection
            .take()
            .ok_or_else(|| js_err("no selection"))?;
        self.selection = Some(feather_selection(&mask, radius));
        Ok(())
    }

    /// Smooth the stored selection (expand then contract) without touching pixels.
    pub fn smooth_selection(&mut self, radius: f64) -> Result<(), JsValue> {
        let mask = self
            .selection
            .take()
            .ok_or_else(|| js_err("smooth_selection: no selection"))?;
        self.selection = Some(smooth_selection(&mask, radius));
        Ok(())
    }

    /// Expand the stored selection by `radius` pixels (Select > Modify).
    pub fn expand_selection(&mut self, radius: f64) -> Result<(), JsValue> {
        let mask = self
            .selection
            .take()
            .ok_or_else(|| js_err("no selection"))?;
        self.selection = Some(expand_selection(&mask, radius));
        Ok(())
    }

    /// Contract the stored selection by `radius` pixels (Select > Modify).
    pub fn contract_selection(&mut self, radius: f64) -> Result<(), JsValue> {
        let mask = self
            .selection
            .take()
            .ok_or_else(|| js_err("no selection"))?;
        self.selection = Some(contract_selection(&mask, radius));
        Ok(())
    }

    /// Grow the stored selection into neighbouring pixels of matching colour.
    pub fn grow_selection(&mut self, pixels: Vec<u8>, tolerance: f64) -> Result<(), JsValue> {
        let w = self.doc.width.max(0) as usize;
        let h = self.doc.height.max(0) as usize;
        if pixels.len() != w * h * 4 {
            return Err(js_err("pixel buffer has the wrong length"));
        }
        let mask = self
            .selection
            .take()
            .ok_or_else(|| js_err("no selection"))?;
        self.selection = Some(grow_selection(&mask, &pixels, w, h, tolerance));
        Ok(())
    }

    /// Select pixels whose colour is close to the target (Select ▸ Colour Range).
    pub fn colour_range_selection(
        &mut self,
        pixels: Vec<u8>,
        colour: &[u8],
        fuzziness: f64,
    ) -> Result<(), JsValue> {
        let w = self.doc.width.max(0) as usize;
        let h = self.doc.height.max(0) as usize;
        if pixels.len() != w * h * 4 {
            return Err(js_err("pixel buffer has the wrong length"));
        }
        if colour.len() < 3 {
            return Err(js_err("colour needs three bytes"));
        }
        self.selection = Some(colour_range_selection(
            &pixels,
            w,
            h,
            [colour[0], colour[1], colour[2]],
            fuzziness,
        ));
        Ok(())
    }

    /// Select every pixel whose colour is close to the stored selection average.
    pub fn similar_selection(&mut self, pixels: Vec<u8>, tolerance: f64) -> Result<(), JsValue> {
        let w = self.doc.width.max(0) as usize;
        let h = self.doc.height.max(0) as usize;
        if pixels.len() != w * h * 4 {
            return Err(js_err("pixel buffer has the wrong length"));
        }
        let mask = self
            .selection
            .take()
            .ok_or_else(|| js_err("no selection"))?;
        self.selection = Some(similar_selection(&mask, &pixels, w, h, tolerance));
        Ok(())
    }
    /// Patch from the stored selection by a pixel offset; undoable as Patch.
    pub fn patch(&mut self, dx: i32, dy: i32) -> Result<bool, JsValue> {
        let before = self.doc.clone();
        let touched = match (self.selection.as_ref(), self.doc.find_mut(self.active)) {
            (Some(mask), Some(layer)) => {
                patch_from_offset(&mut layer.grid, Some(mask), dx as i64, dy as i64).is_some()
            }
            _ => false,
        };
        if touched {
            let after = self.doc.clone();
            self.history.push(HistoryEntry {
                label: "Patch".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: Box::new(move |doc| *doc = after.clone()),
            });
        }
        Ok(touched)
    }

    /// Content-Aware Fill (Smart Fill): rebuild the masked hole inside `rect`.
    pub fn content_aware_fill(
        &mut self,
        rect_json: &str,
        opts_json: &str,
    ) -> Result<bool, JsValue> {
        let rect_v: serde_json::Value = serde_json::from_str(rect_json).map_err(js_err)?;
        let field = |k: &str| -> Result<i64, JsValue> {
            rect_v
                .get(k)
                .and_then(|x| x.as_f64())
                .map(|x| x as i64)
                .ok_or_else(|| js_err(format!("missing rect field {k}")))
        };
        let rect = HealRect {
            x: field("x")?,
            y: field("y")?,
            w: field("w")?,
            h: field("h")?,
        };
        let opts_v: serde_json::Value = serde_json::from_str(opts_json).map_err(js_err)?;
        let opt = |k: &str| -> Option<usize> {
            opts_v.get(k).and_then(|x| x.as_u64()).map(|x| x as usize)
        };
        let opts = HealOptions {
            patch: opt("patch"),
            search: opt("search"),
            stride: opt("stride"),
            smooth: opt("smooth"),
            passes: opt("passes"),
            max_candidates: opt("max_candidates").or_else(|| opt("maxCandidates")),
        };
        let before = self.doc.clone();
        let touched = match (self.selection.as_ref(), self.doc.find_mut(self.active)) {
            (Some(mask), Some(layer)) => {
                core_content_aware_fill(&mut layer.grid, rect, Some(mask), opts).is_some()
            }
            _ => false,
        };
        if touched {
            let after = self.doc.clone();
            self.history.push(HistoryEntry {
                label: "Smart Fill".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: Box::new(move |doc| *doc = after.clone()),
            });
        }
        Ok(touched)
    }
    /// Spot-heal the selected rect by rebuilding it from its surroundings.
    pub fn spot_heal(&mut self, rect_json: &str) -> Result<bool, JsValue> {
        let v: serde_json::Value = serde_json::from_str(rect_json).map_err(js_err)?;
        let field = |k: &str| -> Result<i64, JsValue> {
            v.get(k)
                .and_then(|x| x.as_f64())
                .map(|x| x as i64)
                .ok_or_else(|| js_err(format!("missing rect field {k}")))
        };
        let rect = HealRect {
            x: field("x")?,
            y: field("y")?,
            w: field("w")?,
            h: field("h")?,
        };
        let before = self.doc.clone();
        let touched = match (self.selection.as_ref(), self.doc.find_mut(self.active)) {
            (Some(mask), Some(layer)) => {
                spot_heal(&mut layer.grid, rect, Some(mask), HealOptions::default()).is_some()
            }
            _ => false,
        };
        if touched {
            let after = self.doc.clone();
            self.history.push(HistoryEntry {
                label: "Spot Healing".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: Box::new(move |doc| *doc = after.clone()),
            });
        }
        Ok(touched)
    }

    /// Store a hard rectangular selection for Delete-under-selection.
    pub fn select_rect(&mut self, x: f64, y: f64, width: f64, height: f64) {
        let mut mask = SelectionMask::new(self.doc.width, self.doc.height);
        mask.select_rect(x, y, width, height);
        self.selection = Some(mask);
    }

    /// Store a hard elliptical selection for Delete-under-selection.
    pub fn select_ellipse(&mut self, x: f64, y: f64, width: f64, height: f64) {
        let mut mask = SelectionMask::new(self.doc.width, self.doc.height);
        mask.select_ellipse(x, y, width, height);
        self.selection = Some(mask);
    }

    /// Store an antialiased polygon selection for Delete-under-selection.
    pub fn select_polygon(&mut self, points: Vec<f64>, winding: String) -> Result<bool, JsValue> {
        if points.len() % 2 != 0 {
            return Err(js_err("polygon points must be x,y pairs"));
        }
        let mut pts: Vec<[f64; 2]> = Vec::with_capacity(points.len() / 2);
        for pair in points.chunks_exact(2) {
            pts.push([pair[0], pair[1]]);
        }
        let mut mask = SelectionMask::new(self.doc.width, self.doc.height);
        let ok = mask.select_polygon(&pts, winding == "nonzero");
        self.selection = Some(mask);
        Ok(ok)
    }

    /// Erase pixels under the stored selection; undoable as `Delete`.
    /// Drop the current selection mask without editing pixels (Ctrl+D / Deselect).
    pub fn deselect(&mut self) {
        self.selection = None;
    }

    pub fn clear_selection(&mut self) -> Result<bool, JsValue> {
        let Some(mask) = self.selection.as_ref() else {
            return Ok(false);
        };
        let before = self.doc.clone();
        let touched = match self.doc.find_mut(self.active) {
            Some(layer) => {
                clear_masked(&mut layer.grid, mask);
                true
            }
            None => return Err(js_err("engine: unknown active layer")),
        };
        if touched {
            let after = self.doc.clone();
            self.history.push(HistoryEntry {
                label: "Delete".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: Box::new(move |doc| *doc = after.clone()),
            });
        }
        Ok(touched)
    }

    /// Flatten every visible layer into one `Flattened` layer.
    ///
    /// The browser uses this as the first editing command routed through the
    /// Rust engine. Engine history is reset because the browser wraps the
    /// returned project in its own undo entry.
    /// Fill an unmasked rect (Edit > Fill) on the active layer.
    pub fn fill_plane(
        &mut self,
        rect_json: &str,
        color_json: &str,
        opacity: Option<f64>,
        mode: Option<String>,
    ) -> Result<u64, JsValue> {
        let rect: serde_json::Value =
            serde_json::from_str(rect_json).map_err(|e| js_err(format!("fill rect: {e}")))?;
        let color: serde_json::Value =
            serde_json::from_str(color_json).map_err(|e| js_err(format!("fill color: {e}")))?;
        let num = |v: &serde_json::Value, k: &str| -> f64 {
            v.get(k).and_then(|x| x.as_f64()).unwrap_or(0.0)
        };
        let fill_rect = FillRect {
            x: num(&rect, "x"),
            y: num(&rect, "y"),
            w: num(&rect, "w"),
            h: num(&rect, "h"),
        };
        let fill_color = FillColor {
            r: num(&color, "r"),
            g: num(&color, "g"),
            b: num(&color, "b"),
            a: num(&color, "a"),
        };
        let mode_owned = mode.unwrap_or_else(|| "normal".to_string());
        let fill_opts = FillOptions {
            opacity,
            mask: None,
            mode: Some(mode_owned.as_str()),
        };
        let before = self.doc.clone();
        let touched = self
            .doc
            .find_mut(self.active)
            .map(|layer| fill_plane(&mut layer.grid, fill_rect, fill_color, fill_opts))
            .unwrap_or(0);
        if touched > 0 {
            self.history.push(HistoryEntry {
                label: "Fill".to_string(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: {
                    let after = self.doc.clone();
                    Box::new(move |doc| *doc = after.clone())
                },
            });
        }
        Ok(touched)
    }

    pub fn move_pixels(&mut self, dx: i32, dy: i32) -> Result<bool, JsValue> {
        let before = self.doc.clone();
        let snap = {
            let layer = self
                .doc
                .find(self.active)
                .ok_or_else(|| js_err("move_pixels: active layer is missing"))?;
            snapshot_grid(&layer.grid)
        };
        let touched = self
            .doc
            .find_mut(self.active)
            .map(|layer| {
                apply_layer_move(&mut layer.grid, &snap, dx as i64, dy as i64, None).is_some()
            })
            .unwrap_or(false);
        if touched {
            self.history.push(HistoryEntry {
                label: "Nudge".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: {
                    let after = self.doc.clone();
                    Box::new(move |doc| *doc = after.clone())
                },
            });
        }
        Ok(touched)
    }

    pub fn refine_selection(
        &mut self,
        radius: f64,
        feather: f64,
        out_below: u8,
        in_above: u8,
    ) -> Result<bool, JsValue> {
        let mask = self
            .selection
            .take()
            .ok_or_else(|| js_err("refine_selection: no selection"))?;
        let px = {
            let layer = self
                .doc
                .find(self.active)
                .ok_or_else(|| js_err("refine_selection: layer is missing"))?;
            sample_grid(&layer.grid, self.doc.width, self.doc.height)
                .map_err(|e| js_err(format!("refine_selection: sample: {e}")))?
        };
        self.selection = Some(refine_selection(
            &mask,
            &px,
            self.doc.width,
            self.doc.height,
            RefineOptions {
                radius,
                feather,
                out_below,
                in_above,
            },
        ));
        Ok(true)
    }

    pub fn flatten(&mut self) -> Result<(), JsValue> {
        if self.doc.layer_count() < 2 {
            return Ok(());
        }
        let width = self.doc.width;
        let height = self.doc.height;
        let pixels = self.doc.composite().map_err(js_err)?;
        let mut next = Document::new(width, height).map_err(js_err)?;
        let id = next.add_layer("Flattened");
        next.find_mut(id)
            .ok_or_else(|| js_err("engine: flattened layer missing"))?
            .grid
            .write_rect(0, 0, width, height, &pixels)
            .map_err(js_err)?;
        self.doc = next;
        self.active = id;
        self.history = History::default();
        Ok(())
    }

    /// Merge the active layer down and return the surviving layer id.
    /// Duplicate a layer (subtree included) directly above its source.
    pub fn duplicate_layer(&mut self, id: u32) -> Result<u32, JsValue> {
        let before = self.doc.clone();
        let new_id = self.doc.duplicate_layer(id as LayerId).map_err(js_err)?;
        let after = self.doc.clone();
        self.history.push(HistoryEntry {
            label: "Duplicate Layer".into(),
            bytes: 0,
            undo: Box::new(move |doc| *doc = before.clone()),
            redo: Box::new(move |doc| *doc = after.clone()),
        });
        self.active = new_id;
        Ok(new_id as u32)
    }

    pub fn merge_down(&mut self) -> Result<u32, JsValue> {
        let before = self.doc.clone();
        let below = self.doc.merge_down(self.active).map_err(js_err)?;
        let after = self.doc.clone();
        self.history.push(HistoryEntry {
            label: "Merge Down".into(),
            bytes: 0,
            undo: Box::new(move |doc| *doc = before.clone()),
            redo: Box::new(move |doc| *doc = after.clone()),
        });
        self.active = below;
        Ok(below as u32)
    }

    /// Trim uniform borders from the composited document.
    ///
    /// Returns false without changing the document when there is nothing to
    /// trim. Engine history is reset because the browser wraps the result in
    /// its own undo entry, like the other whole-document image operations.
    pub fn trim(&mut self, tolerance: u8) -> Result<bool, JsValue> {
        match guazzo_core::imageops::trim_document(&self.doc, tolerance).map_err(js_err)? {
            Some(next) => {
                self.swap_document(next);
                Ok(true)
            }
            None => Ok(false),
        }
    }

    /// Image Size: resample every layer to the requested dimensions.
    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), JsValue> {
        let next = guazzo_core::resize::resize_document(&self.doc, width as i64, height as i64)
            .map_err(js_err)?;
        self.swap_document(next);
        Ok(())
    }

    /// Crop the document to a rectangle, re-anchoring every layer.
    pub fn crop(&mut self, x: u32, y: u32, width: u32, height: u32) -> Result<(), JsValue> {
        let next = guazzo_core::resize::crop_document(
            &self.doc,
            x as i64,
            y as i64,
            width as i64,
            height as i64,
        )
        .map_err(js_err)?;
        self.swap_document(next);
        Ok(())
    }
    /// Canvas Size: keep pixels, re-anchor in a new canvas.
    pub fn resize_canvas(
        &mut self,
        width: u32,
        height: u32,
        ax: f64,
        ay: f64,
    ) -> Result<(), JsValue> {
        let next = guazzo_core::resize::canvas_resize_document(
            &self.doc,
            width as i64,
            height as i64,
            ax,
            ay,
        )
        .map_err(js_err)?;
        self.swap_document(next);
        Ok(())
    }

    /// Free Transform: affine rotate/scale/translate of the active layer.
    pub fn transform(&mut self, spec_json: &str) -> Result<bool, JsValue> {
        let value: serde_json::Value =
            serde_json::from_str(spec_json).map_err(|e| js_err(format!("transform spec: {e}")))?;
        let num = |key: &str| -> Result<f64, JsValue> {
            value
                .get(key)
                .and_then(serde_json::Value::as_f64)
                .ok_or_else(|| js_err(format!("transform spec: {key} must be a number")))
        };
        let spec = TransformSpec {
            angle_deg: num("angleDeg")?,
            scale_x: num("scaleX")?,
            scale_y: num("scaleY")?,
            dx: num("dx")?,
            dy: num("dy")?,
        };
        let before = self.doc.clone();
        let touched = self
            .doc
            .find_mut(self.active)
            .map(|layer| {
                transform_layer(layer, &spec);
                true
            })
            .unwrap_or(false);
        if touched {
            self.history.push(HistoryEntry {
                label: "Transform".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: {
                    let after = self.doc.clone();
                    Box::new(move |doc| *doc = after.clone())
                },
            });
        }
        Ok(touched)
    }

    /// Full Free Transform on the active layer: skew, perspective and warp.
    pub fn full_transform(&mut self, spec_json: &str) -> Result<bool, JsValue> {
        let value: serde_json::Value = serde_json::from_str(spec_json)
            .map_err(|e| js_err(format!("full transform spec: {e}")))?;
        let spec = parse_full_transform(&value)?;
        let before = self.doc.clone();
        let touched = self
            .doc
            .find_mut(self.active)
            .map(|layer| {
                transform_layer_full(layer, &spec);
                true
            })
            .unwrap_or(false);
        if touched {
            self.history.push(HistoryEntry {
                label: "Full Transform".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: {
                    let after = self.doc.clone();
                    Box::new(move |doc| *doc = after.clone())
                },
            });
        }
        Ok(touched)
    }

    /// Full Free Transform of the current selection contents.
    pub fn full_transform_selection(&mut self, spec_json: &str) -> Result<bool, JsValue> {
        let value: serde_json::Value = serde_json::from_str(spec_json)
            .map_err(|e| js_err(format!("full transform spec: {e}")))?;
        let spec = parse_full_transform(&value)?;
        let mut moved = self
            .selection
            .clone()
            .ok_or_else(|| js_err("full transform selection: no selection"))?;
        let before = self.doc.clone();
        let touched = self
            .doc
            .find_mut(self.active)
            .map(|layer| core_transform_selection(layer, &mut moved, &spec).is_ok())
            .unwrap_or(false);
        if touched {
            self.selection = Some(moved);
            self.history.push(HistoryEntry {
                label: "Full Transform Selection".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: {
                    let after = self.doc.clone();
                    Box::new(move |doc| *doc = after.clone())
                },
            });
        }
        Ok(touched)
    }
    /// Crystallize filter on the active layer.
    pub fn crystallize(
        &mut self,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        cell: f64,
    ) -> Result<bool, JsValue> {
        let before = self.doc.clone();
        let touched = self
            .doc
            .find_mut(self.active)
            .map(|layer| {
                crystallize(&mut layer.grid, FilterRect { x, y, w, h }, cell);
                true
            })
            .unwrap_or(false);
        if touched {
            self.history.push(HistoryEntry {
                label: "Crystallize".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: {
                    let after = self.doc.clone();
                    Box::new(move |doc| *doc = after.clone())
                },
            });
        }
        Ok(touched)
    }
    /// Pinch / Spherize filter on the active layer.
    pub fn spherize(
        &mut self,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        amount: f64,
        mode: &str,
    ) -> Result<bool, JsValue> {
        let is_pinch = mode == "pinch";
        let filter_mode = if is_pinch {
            SpherizeMode::Pinch
        } else {
            SpherizeMode::Spherize
        };
        let label = if is_pinch { "Pinch" } else { "Spherize" };
        let before = self.doc.clone();
        let touched = self
            .doc
            .find_mut(self.active)
            .map(|layer| {
                spherize(
                    &mut layer.grid,
                    FilterRect { x, y, w, h },
                    amount,
                    filter_mode,
                );
                true
            })
            .unwrap_or(false);
        if touched {
            self.history.push(HistoryEntry {
                label: label.into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: {
                    let after = self.doc.clone();
                    Box::new(move |doc| *doc = after.clone())
                },
            });
        }
        Ok(touched)
    }
    /// Motion Blur filter on the active layer.
    pub fn motion_blur(
        &mut self,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        angle_deg: f64,
        distance: f64,
    ) -> Result<bool, JsValue> {
        let before = self.doc.clone();
        let touched = self
            .doc
            .find_mut(self.active)
            .map(|layer| {
                motion_blur(
                    &mut layer.grid,
                    FilterRect { x, y, w, h },
                    angle_deg,
                    distance,
                    None,
                );
                true
            })
            .unwrap_or(false);
        if touched {
            self.history.push(HistoryEntry {
                label: "Motion Blur".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: {
                    let after = self.doc.clone();
                    Box::new(move |doc| *doc = after.clone())
                },
            });
        }
        Ok(touched)
    }
    /// Polar Coordinates filter on the active layer.
    pub fn polar_coordinates(
        &mut self,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        mode: &str,
    ) -> Result<bool, JsValue> {
        let before = self.doc.clone();
        let mode = if mode == "polar-to-rect" {
            PolarMode::PolarToRect
        } else {
            PolarMode::RectToPolar
        };
        let touched = self
            .doc
            .find_mut(self.active)
            .map(|layer| {
                polar_coordinates(&mut layer.grid, FilterRect { x, y, w, h }, mode);
                true
            })
            .unwrap_or(false);
        if touched {
            self.history.push(HistoryEntry {
                label: "Polar Coordinates".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: {
                    let after = self.doc.clone();
                    Box::new(move |doc| *doc = after.clone())
                },
            });
        }
        Ok(touched)
    }
    /// Wave filter on the active layer.
    #[expect(
        clippy::too_many_arguments,
        reason = "wasm-bindgen cannot bundle wave arguments"
    )]
    pub fn wave(
        &mut self,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        amplitude: f64,
        wavelength: f64,
        phase: f64,
    ) -> Result<bool, JsValue> {
        let before = self.doc.clone();
        let touched = self
            .doc
            .find_mut(self.active)
            .map(|layer| {
                wave(
                    &mut layer.grid,
                    FilterRect { x, y, w, h },
                    amplitude,
                    wavelength,
                    phase,
                );
                true
            })
            .unwrap_or(false);
        if touched {
            self.history.push(HistoryEntry {
                label: "Wave".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: {
                    let after = self.doc.clone();
                    Box::new(move |doc| *doc = after.clone())
                },
            });
        }
        Ok(touched)
    }
    /// Simple adjustment (brightness / contrast / saturation / hue) on the active layer.
    /// Mirrors src/engine/adjust.ts::adjustPixel byte for byte.
    pub fn simple_adjust(
        &mut self,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        kind: &str,
        amount: f64,
    ) -> Result<bool, JsValue> {
        let label = match kind {
            "brightness" => "Brightness",
            "contrast" => "Contrast",
            "saturation" => "Saturation",
            "hue" => "Hue",
            other => return Err(js_err(format!("unknown simple adjustment {other}"))),
        }
        .to_string();
        let before = self.doc.clone();
        let touched = self
            .doc
            .find_mut(self.active)
            .map(|layer| {
                apply_simple_adjust_to_grid(
                    &mut layer.grid,
                    x as i64,
                    y as i64,
                    w as i64,
                    h as i64,
                    kind,
                    amount,
                );
                true
            })
            .unwrap_or(false);
        if touched {
            self.history.push(HistoryEntry {
                label,
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: {
                    let after = self.doc.clone();
                    Box::new(move |doc| *doc = after.clone())
                },
            });
        }
        Ok(touched)
    }
    /// Destructive adjustment (invert / posterize / threshold / grayscale) on the active layer.
    pub fn adjust(
        &mut self,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        kind: &str,
        amount: f64,
    ) -> Result<bool, JsValue> {
        let (native_kind, label) = match kind {
            "invert" => ("invert", "Invert".to_string()),
            "posterize" => ("posterize", format!("Posterize {}", amount as i64)),
            "threshold" => ("threshold", format!("Threshold {}", amount as i64)),
            "grayscale" => ("desaturate", "Grayscale".to_string()),
            other => return Err(js_err(format!("unknown adjustment {other}"))),
        };
        let spec = match native_kind {
            "posterize" => serde_json::json!({"kind":"posterize","posterizeLevels":amount}),
            "threshold" => serde_json::json!({"kind":"threshold","thresholdLevel":amount}),
            other => serde_json::json!({"kind":other}),
        };
        let before = self.doc.clone();
        let touched = self
            .doc
            .find_mut(self.active)
            .map(|layer| {
                apply_adjust_to_grid(
                    &mut layer.grid,
                    x as i64,
                    y as i64,
                    w as i64,
                    h as i64,
                    &spec,
                );
                true
            })
            .unwrap_or(false);
        if touched {
            self.history.push(HistoryEntry {
                label,
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: {
                    let after = self.doc.clone();
                    Box::new(move |doc| *doc = after.clone())
                },
            });
        }
        Ok(touched)
    }
    /// Classic neighbour filters (blur / sharpen / unsharp / noise) on the active layer.
    pub fn classic_filter(
        &mut self,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        kind: &str,
        amount: f64,
    ) -> Result<bool, JsValue> {
        let (filter_kind, label) = match kind {
            "blur" => (FilterKind::Blur, "Gaussian Blur"),
            "sharpen" => (FilterKind::Sharpen, "Sharpen"),
            "unsharp" => (FilterKind::Unsharp, "Unsharp Mask"),
            "noise" => (FilterKind::Noise, "Add Noise"),
            other => return Err(js_err(format!("unknown classic filter {other}"))),
        };
        let before = self.doc.clone();
        let touched = self
            .doc
            .find_mut(self.active)
            .map(|layer| {
                apply_filter(
                    &mut layer.grid,
                    x as i64,
                    y as i64,
                    w as i64,
                    h as i64,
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
            self.history.push(HistoryEntry {
                label: label.into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: {
                    let after = self.doc.clone();
                    Box::new(move |doc| *doc = after.clone())
                },
            });
        }
        Ok(touched)
    }
    /// Pixelate (Mosaic) filter on the active layer.
    pub fn pixelate(
        &mut self,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        amount: f64,
    ) -> Result<bool, JsValue> {
        let before = self.doc.clone();
        let touched = self
            .doc
            .find_mut(self.active)
            .map(|layer| {
                apply_filter(
                    &mut layer.grid,
                    x as i64,
                    y as i64,
                    w as i64,
                    h as i64,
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
            self.history.push(HistoryEntry {
                label: "Pixelate".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: {
                    let after = self.doc.clone();
                    Box::new(move |doc| *doc = after.clone())
                },
            });
        }
        Ok(touched)
    }
    /// Ripple filter on the active layer.
    #[expect(
        clippy::too_many_arguments,
        reason = "wasm-bindgen cannot bundle ripple arguments"
    )]
    pub fn ripple(
        &mut self,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        amount: f64,
        wavelength: f64,
        phase: f64,
    ) -> Result<bool, JsValue> {
        let before = self.doc.clone();
        let touched = self
            .doc
            .find_mut(self.active)
            .map(|layer| {
                ripple(
                    &mut layer.grid,
                    FilterRect { x, y, w, h },
                    amount,
                    wavelength,
                    phase,
                );
                true
            })
            .unwrap_or(false);
        if touched {
            self.history.push(HistoryEntry {
                label: "Ripple".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: {
                    let after = self.doc.clone();
                    Box::new(move |doc| *doc = after.clone())
                },
            });
        }
        Ok(touched)
    }
    /// Radial Blur filter (zoom or spin) on the active layer.
    pub fn radial_blur(
        &mut self,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        amount: f64,
        mode: &str,
    ) -> Result<bool, JsValue> {
        let before = self.doc.clone();
        let mode = if mode == "spin" {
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
                radial_blur(
                    &mut layer.grid,
                    FilterRect { x, y, w, h },
                    amount,
                    mode,
                    None,
                    None,
                );
                true
            })
            .unwrap_or(false);
        if touched {
            self.history.push(HistoryEntry {
                label: label.into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: {
                    let after = self.doc.clone();
                    Box::new(move |doc| *doc = after.clone())
                },
            });
        }
        Ok(touched)
    }
    /// Twirl filter on the active layer.
    pub fn twirl(
        &mut self,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        angle_deg: f64,
    ) -> Result<bool, JsValue> {
        let before = self.doc.clone();
        let touched = self
            .doc
            .find_mut(self.active)
            .map(|layer| {
                twirl(&mut layer.grid, FilterRect { x, y, w, h }, angle_deg);
                true
            })
            .unwrap_or(false);
        if touched {
            self.history.push(HistoryEntry {
                label: "Twirl".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: {
                    let after = self.doc.clone();
                    Box::new(move |doc| *doc = after.clone())
                },
            });
        }
        Ok(touched)
    }
    /// Lens Flare render filter on the active layer.
    #[expect(
        clippy::too_many_arguments,
        reason = "wasm-bindgen cannot bundle lens flare arguments"
    )]
    pub fn lens_flare(
        &mut self,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        cx: f64,
        cy: f64,
        brightness: f64,
    ) -> Result<bool, JsValue> {
        let before = self.doc.clone();
        let touched = self
            .doc
            .find_mut(self.active)
            .map(|layer| {
                lens_flare(
                    &mut layer.grid,
                    FilterRect { x, y, w, h },
                    cx,
                    cy,
                    brightness,
                );
                true
            })
            .unwrap_or(false);
        if touched {
            self.history.push(HistoryEntry {
                label: "Lens Flare".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: {
                    let after = self.doc.clone();
                    Box::new(move |doc| *doc = after.clone())
                },
            });
        }
        Ok(touched)
    }
    /// Oil Paint filter on the active layer.
    pub fn oil_paint(
        &mut self,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        radius: f64,
        levels: i32,
    ) -> Result<bool, JsValue> {
        let before = self.doc.clone();
        let touched = self
            .doc
            .find_mut(self.active)
            .map(|layer| {
                oil_paint(
                    &mut layer.grid,
                    FilterRect { x, y, w, h },
                    radius,
                    levels.max(1) as usize,
                );
                true
            })
            .unwrap_or(false);
        if touched {
            self.history.push(HistoryEntry {
                label: "Oil Paint".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: {
                    let after = self.doc.clone();
                    Box::new(move |doc| *doc = after.clone())
                },
            });
        }
        Ok(touched)
    }
    /// Clouds / Difference Clouds render filter on the active layer.
    pub fn clouds(
        &mut self,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        options: &str,
    ) -> Result<bool, JsValue> {
        let v: serde_json::Value = serde_json::from_str(options).map_err(js_err)?;
        let seed = v
            .get("seed")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(1) as u32;
        let opacity = v
            .get("opacity")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(1.0);
        let mode = match v.get("mode").and_then(serde_json::Value::as_str) {
            Some("difference") => CloudMode::Difference,
            _ => CloudMode::Clouds,
        };
        let label = if mode == CloudMode::Difference {
            "Difference Clouds"
        } else {
            "Clouds"
        };
        let before = self.doc.clone();
        let touched = self
            .doc
            .find_mut(self.active)
            .map(|layer| {
                clouds(
                    &mut layer.grid,
                    FilterRect { x, y, w, h },
                    seed,
                    opacity,
                    mode,
                );
                true
            })
            .unwrap_or(false);
        if touched {
            self.history.push(HistoryEntry {
                label: label.into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: {
                    let after = self.doc.clone();
                    Box::new(move |doc| *doc = after.clone())
                },
            });
        }
        Ok(touched)
    }
    /// Trace Contour filter on the active layer.
    pub fn trace_contour(
        &mut self,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        level: f64,
    ) -> Result<bool, JsValue> {
        let before = self.doc.clone();
        let touched = self
            .doc
            .find_mut(self.active)
            .map(|layer| {
                trace_contour(&mut layer.grid, FilterRect { x, y, w, h }, level);
                true
            })
            .unwrap_or(false);
        if touched {
            self.history.push(HistoryEntry {
                label: "Trace Contour".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: {
                    let after = self.doc.clone();
                    Box::new(move |doc| *doc = after.clone())
                },
            });
        }
        Ok(touched)
    }
    /// Find Edges filter on the active layer.
    pub fn find_edges(&mut self, x: f64, y: f64, w: f64, h: f64) -> Result<bool, JsValue> {
        let before = self.doc.clone();
        let touched = self
            .doc
            .find_mut(self.active)
            .map(|layer| {
                find_edges(&mut layer.grid, FilterRect { x, y, w, h }, None);
                true
            })
            .unwrap_or(false);
        if touched {
            self.history.push(HistoryEntry {
                label: "Find Edges".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: {
                    let after = self.doc.clone();
                    Box::new(move |doc| *doc = after.clone())
                },
            });
        }
        Ok(touched)
    }
    /// Emboss filter on the active layer.
    #[expect(
        clippy::too_many_arguments,
        reason = "wasm-bindgen cannot bundle emboss arguments"
    )]
    pub fn emboss(
        &mut self,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        angle_deg: f64,
        height: f64,
        amount: f64,
    ) -> Result<bool, JsValue> {
        let before = self.doc.clone();
        let touched = self
            .doc
            .find_mut(self.active)
            .map(|layer| {
                emboss(
                    &mut layer.grid,
                    FilterRect { x, y, w, h },
                    angle_deg,
                    height,
                    amount,
                );
                true
            })
            .unwrap_or(false);
        if touched {
            self.history.push(HistoryEntry {
                label: "Emboss".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: {
                    let after = self.doc.clone();
                    Box::new(move |doc| *doc = after.clone())
                },
            });
        }
        Ok(touched)
    }
    /// High Pass filter on the active layer.
    pub fn high_pass(
        &mut self,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        radius: f64,
    ) -> Result<bool, JsValue> {
        let before = self.doc.clone();
        let touched = self
            .doc
            .find_mut(self.active)
            .map(|layer| {
                high_pass(&mut layer.grid, FilterRect { x, y, w, h }, radius);
                true
            })
            .unwrap_or(false);
        if touched {
            self.history.push(HistoryEntry {
                label: "High Pass".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: {
                    let after = self.doc.clone();
                    Box::new(move |doc| *doc = after.clone())
                },
            });
        }
        Ok(touched)
    }
    /// Minimum / Maximum filter on the active layer.
    pub fn min_max(
        &mut self,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        radius: f64,
        mode: &str,
    ) -> Result<bool, JsValue> {
        let is_max = mode == "maximum";
        let before = self.doc.clone();
        let touched = self
            .doc
            .find_mut(self.active)
            .map(|layer| {
                min_max(
                    &mut layer.grid,
                    FilterRect { x, y, w, h },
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
            self.history.push(HistoryEntry {
                label: (if is_max { "Maximum" } else { "Minimum" }).into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: {
                    let after = self.doc.clone();
                    Box::new(move |doc| *doc = after.clone())
                },
            });
        }
        Ok(touched)
    }
    /// Offset filter: wrap the active layer pixels by (dx, dy).
    pub fn offset_filter(
        &mut self,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        dx: f64,
        dy: f64,
    ) -> Result<bool, JsValue> {
        let before = self.doc.clone();
        let touched = self
            .doc
            .find_mut(self.active)
            .map(|layer| {
                offset_filter(&mut layer.grid, FilterRect { x, y, w, h }, dx, dy);
                true
            })
            .unwrap_or(false);
        if touched {
            self.history.push(HistoryEntry {
                label: "Offset".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: {
                    let after = self.doc.clone();
                    Box::new(move |doc| *doc = after.clone())
                },
            });
        }
        Ok(touched)
    }
    /// Solarize: invert colour channels above a threshold on the active layer.
    pub fn solarize(
        &mut self,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        threshold: f64,
    ) -> Result<bool, JsValue> {
        let before = self.doc.clone();
        let touched = self
            .doc
            .find_mut(self.active)
            .map(|layer| {
                solarize(&mut layer.grid, FilterRect { x, y, w, h }, threshold);
                true
            })
            .unwrap_or(false);
        if touched {
            self.history.push(HistoryEntry {
                label: "Solarize".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: {
                    let after = self.doc.clone();
                    Box::new(move |doc| *doc = after.clone())
                },
            });
        }
        Ok(touched)
    }
    /// Dust & Scratches: median filter with a small window on the active layer.
    pub fn dust_scratches(
        &mut self,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        radius: f64,
    ) -> Result<bool, JsValue> {
        let before = self.doc.clone();
        let touched = self
            .doc
            .find_mut(self.active)
            .map(|layer| {
                dust_scratches(&mut layer.grid, FilterRect { x, y, w, h }, radius, None);
                true
            })
            .unwrap_or(false);
        if touched {
            self.history.push(HistoryEntry {
                label: "Dust & Scratches".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: {
                    let after = self.doc.clone();
                    Box::new(move |doc| *doc = after.clone())
                },
            });
        }
        Ok(touched)
    }

    /// Median filter: per-channel median over a square window on the active layer.
    pub fn median_filter(
        &mut self,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        radius: f64,
    ) -> Result<bool, JsValue> {
        let before = self.doc.clone();
        let touched = self
            .doc
            .find_mut(self.active)
            .map(|layer| {
                median_filter(&mut layer.grid, FilterRect { x, y, w, h }, radius, None);
                true
            })
            .unwrap_or(false);
        if touched {
            self.history.push(HistoryEntry {
                label: "Median".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: {
                    let after = self.doc.clone();
                    Box::new(move |doc| *doc = after.clone())
                },
            });
        }
        Ok(touched)
    }

    /// Box Blur: separable repeated box average over a rect of the active layer.
    pub fn box_blur(
        &mut self,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        radius: f64,
        iterations: i32,
    ) -> Result<bool, JsValue> {
        let before = self.doc.clone();
        let touched = self
            .doc
            .find_mut(self.active)
            .map(|layer| {
                box_blur(
                    &mut layer.grid,
                    FilterRect { x, y, w, h },
                    radius,
                    iterations.max(0) as usize,
                    None,
                );
                true
            })
            .unwrap_or(false);
        if touched {
            self.history.push(HistoryEntry {
                label: "Box Blur".into(),
                bytes: 0,
                undo: Box::new(move |doc| *doc = before.clone()),
                redo: {
                    let after = self.doc.clone();
                    Box::new(move |doc| *doc = after.clone())
                },
            });
        }
        Ok(touched)
    }

    pub fn perspective(&mut self, quad: Vec<f64>, out_w: i32, out_h: i32) -> Result<(), JsValue> {
        if quad.len() != 8 {
            return Err(js_err("perspective: quad must be four x,y pairs"));
        }
        let q: Quad = [
            [quad[0], quad[1]],
            [quad[2], quad[3]],
            [quad[4], quad[5]],
            [quad[6], quad[7]],
        ];
        let result = perspective_crop(&self.doc, q, out_w as i64, out_h as i64)
            .map_err(|e| js_err(format!("perspective: {e}")))?;
        self.swap_document(result.doc);
        Ok(())
    }

    fn swap_document(&mut self, next: Document) {
        let active = self.active;
        self.doc = next;
        if self.doc.find(active).is_none() {
            self.active = self.doc.all_layers().last().copied().unwrap_or(active);
        }
        self.history = History::default();
    }

    /// Rotate the document by quarter turns: 1 = CW, -1 = CCW, 2 = 180.
    /// Geometry only: layers are re-anchored, text recipes are dropped.
    pub fn rotate(&mut self, quarter_turns: i32) -> Result<(), JsValue> {
        let next = match quarter_turns {
            2 => guazzo_core::imageops::rotate180(&self.doc),
            -1 => guazzo_core::imageops::rotate90(&self.doc, -1),
            1 => guazzo_core::imageops::rotate90(&self.doc, 1),
            _ => return Err(js_err("engine: rotate expects 1, -1 or 2")),
        }
        .map_err(js_err)?;
        self.swap_document(next);
        Ok(())
    }

    /// Mirror the document horizontally when `horizontal`, otherwise vertically.
    pub fn flip(&mut self, horizontal: bool) -> Result<(), JsValue> {
        let next = guazzo_core::imageops::flip(
            &self.doc,
            if horizontal { "horizontal" } else { "vertical" },
        )
        .map_err(js_err)?;
        self.swap_document(next);
        Ok(())
    }

    /// Copies the composited RGBA frame into `out`; returns the byte count.
    pub fn composite_into(&mut self, out: &mut [u8]) -> Result<usize, JsValue> {
        let pixels = self.doc.composite().map_err(js_err)?;
        if out.len() < pixels.len() {
            return Err(js_err("engine: composite buffer too small"));
        }
        out[..pixels.len()].copy_from_slice(&pixels);
        Ok(pixels.len())
    }

    pub fn project_json(&self, name: &str) -> String {
        serde_json::to_string(&guazzo_core::io::serialize_project(&self.doc, name))
            .unwrap_or_else(|_| "null".into())
    }

    /// Serialize the current document with the real PSD writer (read-only).
    pub fn project_psd_bytes(&self) -> Result<Vec<u8>, JsValue> {
        guazzo_format::psd::document_to_psd(&self.doc).map_err(js_err)
    }

    fn sanitize_active(&mut self) {
        if self.doc.find(self.active).is_none() {
            if let Some(id) = self.doc.all_layers().last().copied() {
                self.active = id;
            }
        }
    }

    pub fn undo(&mut self) -> bool {
        let changed = self.history.undo(&mut self.doc);
        if changed {
            self.sanitize_active();
        }
        changed
    }

    pub fn redo(&mut self) -> bool {
        let changed = self.history.redo(&mut self.doc);
        if changed {
            self.sanitize_active();
        }
        changed
    }

    pub fn history_labels(&self) -> String {
        serde_json::to_string(&self.history.labels()).unwrap_or_else(|_| "[]".into())
    }
}
