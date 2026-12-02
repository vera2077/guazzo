//! PSD import/export facade. Binary parsing is delegated to `ag-psd`; this
//! module owns Guazzo's document mapping and its size guards.

use ag_psd::psd::{
    AdjustmentLayer, AntiAlias, BevelDirection, BevelStyle, BezierKnot, BezierPath,
    BlackAndWhiteAdjustment, BlendMode, BooleanOperation, BrightnessAdjustment,
    ChannelMixerAdjustment, ChannelMixerChannel, Cmyk, Color, ColorBalanceAdjustment,
    ColorBalanceValues, ColorLookupAdjustment, ColorLookupType, ColorMode, ColorStop,
    CurvesAdjustment, CurvesPoint, EffectGradient as AgEffectGradient, EffectSolidGradient,
    ExposureAdjustment, ExtraGradientInfo, FillRule, Font, GlowSource, GlowTechnique,
    GradientMapAdjustment, GradientMapType, GradientStyle, HueSaturationAdjustment,
    HueSaturationAdjustmentChannel, InvertAdjustment, Justification, Layer as AgLayer,
    LayerAdditionalInfo, LayerEffectBevel, LayerEffectGradientOverlay, LayerEffectInnerGlow,
    LayerEffectShadow, LayerEffectSolidFill, LayerEffectStroke, LayerEffectsInfo,
    LayerEffectsOuterGlow, LayerMaskData, LayerTextData, LayerVectorMask, LevelsAdjustment,
    LevelsAdjustmentChannel, LutFormat, OpacityStop, Orientation, ParagraphStyle,
    PhotoFilterAdjustment, PixelData, PlacedLayer, PlacedLayerType, PosterizeAdjustment, Psd,
    ReadOptions, Rgb, RgbBgrOrder, SectionDivider, SectionDividerType, SelectiveColorAdjustment,
    SelectiveColorMode, StrokeFillType, StrokePosition, TextGridding, TextShapeType, TextStyle,
    TextStyleRun, ThresholdAdjustment, Units, UnitsValue, VectorContent, VibranceAdjustment,
    WriteOptions,
};
/// Convert a PSD vector mask to the JSON recipe stored on a Guazzo layer.
fn vector_mask_to_json(mask: &LayerVectorMask) -> Value {
    let paths = mask
        .paths
        .iter()
        .map(|path| {
            let operation = match path.operation {
                Some(BooleanOperation::Exclude) => serde_json::json!("exclude"),
                Some(BooleanOperation::Combine) => serde_json::json!("combine"),
                Some(BooleanOperation::Subtract) => serde_json::json!("subtract"),
                Some(BooleanOperation::Intersect) => serde_json::json!("intersect"),
                None => Value::Null,
            };
            let fill_rule = match path.fill_rule {
                FillRule::EvenOdd => "even-odd",
                FillRule::NonZero => "non-zero",
            };
            let knots = path
                .knots
                .iter()
                .map(|knot| {
                    let mut values: Vec<Value> =
                        knot.points.iter().map(|v| serde_json::json!(v)).collect();
                    values.push(serde_json::json!(knot.linked));
                    Value::Array(values)
                })
                .collect::<Vec<_>>();
            serde_json::json!({
                "open": path.open,
                "operation": operation,
                "fillRule": fill_rule,
                "knots": knots,
            })
        })
        .collect::<Vec<_>>();
    serde_json::json!({
        "invert": mask.invert,
        "notLink": mask.not_link,
        "disable": mask.disable,
        "fillStartsWithAllPixels": mask.fill_starts_with_all_pixels,
        "paths": paths,
    })
}

/// Rebuild a PSD vector mask from a Guazzo layer's JSON recipe.
fn vector_mask_from_json(value: &Value) -> Option<LayerVectorMask> {
    let path_values = value.get("paths")?.as_array()?;
    let mut paths = Vec::with_capacity(path_values.len());
    for path in path_values {
        let knot_values = path.get("knots")?.as_array()?;
        let mut knots = Vec::with_capacity(knot_values.len());
        for knot in knot_values {
            let values = knot.as_array()?;
            if values.len() < 7 {
                return None;
            }
            let mut points = Vec::with_capacity(6);
            for point in values.iter().take(6) {
                points.push(point.as_f64()?);
            }
            knots.push(BezierKnot {
                linked: values[6].as_bool()?,
                points,
            });
        }
        let operation = match path.get("operation").and_then(Value::as_str) {
            None => None,
            Some("exclude") => Some(BooleanOperation::Exclude),
            Some("combine") => Some(BooleanOperation::Combine),
            Some("subtract") => Some(BooleanOperation::Subtract),
            Some("intersect") => Some(BooleanOperation::Intersect),
            Some(_) => return None,
        };
        let fill_rule = match path.get("fillRule").and_then(Value::as_str) {
            Some("even-odd") => FillRule::EvenOdd,
            Some("non-zero") => FillRule::NonZero,
            _ => return None,
        };
        paths.push(BezierPath {
            open: path.get("open").and_then(Value::as_bool).unwrap_or(false),
            operation,
            knots,
            fill_rule,
        });
    }
    Some(LayerVectorMask {
        invert: value.get("invert").and_then(Value::as_bool),
        not_link: value.get("notLink").and_then(Value::as_bool),
        disable: value.get("disable").and_then(Value::as_bool),
        fill_starts_with_all_pixels: value
            .get("fillStartsWithAllPixels")
            .and_then(Value::as_bool),
        clipboard: None,
        paths,
    })
}
use guazzo_core::docmeta::{MAX_DIM, MAX_PIXELS};
use guazzo_core::document::Fill;
use guazzo_core::document::{Document, LayerKind};
use guazzo_core::effects::{
    EffectBevel, EffectColour, EffectFill, EffectGlow, EffectGradient, EffectGradientStop,
    EffectShadow, EffectStroke, LayerEffects,
};
use guazzo_core::lookuptable::LookupTable;
use guazzo_core::selective::{CmykOffsets, SelectiveMode, SelectiveSettings};
use guazzo_core::smart::SmartSource;
use serde_json::Value;
use std::collections::HashMap;

pub const PSD_MEMORY_LIMIT: usize = 768 * 1024 * 1024;
pub const PSD_MAX_LAYERS: usize = 2000;

/// Read the PSD header before handing bytes to a parser that allocates from it.
/// Returns `None` when the bytes are not a PSD.
pub fn check_psd_header(bytes: &[u8]) -> Result<Option<(u32, u32)>, String> {
    if bytes.len() < 26 || &bytes[0..4] != b"8BPS" {
        return Ok(None);
    }
    let height = u32::from_be_bytes(bytes[14..18].try_into().unwrap());
    let width = u32::from_be_bytes(bytes[18..22].try_into().unwrap());
    if width as f64 > MAX_DIM || height as f64 > MAX_DIM {
        return Err(format!(
            "psd: document is too large ({width} × {height} exceeds the {MAX_DIM}px canvas limit)"
        ));
    }
    if width as f64 * height as f64 > MAX_PIXELS {
        return Err(format!(
            "psd: document is too large ({width} × {height} = {:.1} MP exceeds the {} MP pixel limit)",
            width as f64 * height as f64 / 1e6,
            MAX_PIXELS / 1e6
        ));
    }
    Ok(Some((width, height)))
}

pub struct PsdImport {
    pub doc: Document,
    pub warnings: Vec<String>,
}

/// Import a PSD/PSB into a Document. Pixel layers, groups, opacity, visibility,
/// blend modes, raster masks and basic single-block live text are mapped;
/// adjustment, effects and vector recipes are reported as avoided rather than
/// silently dropped.
pub fn psd_to_document(bytes: &[u8]) -> Result<PsdImport, String> {
    let size = check_psd_header(bytes)?;
    if size.is_none() {
        return Err("psd: not a PSD file".into());
    }
    let options = ReadOptions {
        use_image_data: Some(true),
        ..Default::default()
    };
    let psd = ag_psd::read_psd(bytes, &options)
        .map_err(|e| format!("psd: could not read the file ({e})"))?;
    guard_budget(&psd)?;

    let width = clamp_dim(psd.width as i64);
    let height = clamp_dim(psd.height as i64);
    let mut doc = Document::new(width, height)
        .map_err(|_| "psd: the document dimensions are invalid".to_string())?;
    let mut warnings = Vec::new();
    if psd.bits_per_channel.unwrap_or(8.0) > 8.0 {
        warnings.push(
            "psd: 16-bit channels are read through the 8-bit path; fine detail is lost".into(),
        );
    }
    let linked = extract_linked_files(bytes);
    walk_import(
        &mut doc,
        psd.children.as_deref().unwrap_or(&[]),
        None,
        "",
        &mut warnings,
        &linked,
    )?;
    if doc.all_layers().is_empty() {
        if let Some(pixels) = psd.image_data.or(psd.canvas) {
            let id = doc.add_layer("Background");
            if let Some(layer) = doc.find_mut(id) {
                write_pixels_clipped(
                    &mut layer.grid,
                    0,
                    0,
                    pixels.width as i64,
                    pixels.height as i64,
                    &pixels.data,
                    width,
                    height,
                );
            }
        }
    }
    Ok(PsdImport { doc, warnings })
}

/// Extract embedded linked-file payloads (`lnk2`/`lnkD`/`lnk3`/`lnkE`) straight
/// from the PSD bytes.
///
/// ag-psd 0.3.0 exposes `Psd::linked_files` but neither reads nor writes the
/// corresponding tagged blocks, so smart-object sources would otherwise be
/// unreachable. The block framing is stable across Photoshop versions; the
/// record body follows the same layout the ag-psd writer uses.
fn extract_linked_files(bytes: &[u8]) -> HashMap<String, Vec<u8>> {
    const KEYS: [&[u8; 4]; 4] = [b"lnk2", b"lnkD", b"lnk3", b"lnkE"];
    let mut out = HashMap::new();
    let mut i = 0usize;
    while i + 12 <= bytes.len() {
        if (&bytes[i..i + 4] == b"8BIM" || &bytes[i..i + 4] == b"8B64")
            && KEYS.iter().any(|key| &bytes[i + 4..i + 8] == *key)
        {
            let large = &bytes[i..i + 4] == b"8B64";
            let header = if large { 16 } else { 12 };
            if i + header > bytes.len() {
                break;
            }
            let len = if large {
                read_be_u64(&bytes[i + 8..]).unwrap_or(0) as usize
            } else {
                read_be_u32(&bytes[i + 8..]) as usize
            };
            if len > bytes.len().saturating_sub(i + header) {
                i += 4;
                continue;
            }
            parse_linked_payload(&bytes[i + header..i + header + len], &mut out);
            i += header + len;
        } else {
            i += 1;
        }
    }
    out
}

fn parse_linked_payload(payload: &[u8], out: &mut HashMap<String, Vec<u8>>) {
    let mut pos = 0usize;
    while pos + 8 <= payload.len() {
        let Some(record_len) = read_be_u64(&payload[pos..]) else {
            break;
        };
        let record_len = record_len as usize;
        let start = pos;
        pos += 8;
        if record_len < 24 || start + 8 + record_len > payload.len() {
            break;
        }
        let end = start + 8 + record_len;
        if &payload[pos..pos + 4] != b"liFD" {
            pos = end;
            continue;
        }
        pos += 4;
        let Some(_version) = read_be_u32_checked(payload, &mut pos) else {
            break;
        };
        // Pascal id: length byte, ASCII bytes, padded to an even total.
        let Some(id_len) = payload.get(pos).copied().map(usize::from) else {
            break;
        };
        pos += 1;
        if pos + id_len > end {
            break;
        }
        let id = String::from_utf8_lossy(&payload[pos..pos + id_len]).into_owned();
        pos += id_len;
        if (id_len + 1) % 2 == 1 {
            pos += 1;
        }
        // Unicode name: u32 unit count followed by UTF-16BE units.
        let Some(name_units) = read_be_u32_checked(payload, &mut pos) else {
            break;
        };
        pos = pos.saturating_add(name_units as usize * 2);
        if pos + 24 > end {
            break;
        }
        pos += 8; // type + creator signatures
        let Some(data_len) = read_be_u64(&payload[pos..]) else {
            break;
        };
        pos += 8;
        let Some(descriptor) = payload.get(pos).copied() else {
            break;
        };
        pos += 1;
        if descriptor != 0 {
            let mut reader = ag_psd::reader::PsdReader::new(&payload[pos..end], None, None);
            if ag_psd::descriptor::read_version_and_descriptor(&mut reader).is_err() {
                pos = end;
                continue;
            }
            pos += reader.offset;
        }
        let data_len = data_len as usize;
        if data_len == 0 || pos + data_len > end {
            pos = end;
            continue;
        }
        let data = payload[pos..pos + data_len].to_vec();
        out.insert(id, data);
        pos = end;
    }
}

fn read_be_u32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

fn read_be_u32_checked(bytes: &[u8], pos: &mut usize) -> Option<u32> {
    let value = read_be_u32(bytes.get(*pos..*pos + 4)?);
    *pos += 4;
    Some(value)
}

fn read_be_u64(bytes: &[u8]) -> Option<u64> {
    let raw = bytes.get(..8)?;
    Some(u64::from_be_bytes([
        raw[0], raw[1], raw[2], raw[3], raw[4], raw[5], raw[6], raw[7],
    ]))
}

fn lnk2_block(files: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut payload = Vec::new();
    for (id, data) in files {
        let mut record = vec![0u8; 8];
        record.extend_from_slice(b"liFD");
        record.extend_from_slice(&2u32.to_be_bytes());
        record.push(id.len() as u8);
        record.extend_from_slice(id.as_bytes());
        if (id.len() + 1) % 2 == 1 {
            record.push(0);
        }
        let units: Vec<u16> = "source.png".encode_utf16().collect();
        record.extend_from_slice(&((units.len() + 1) as u32).to_be_bytes());
        for unit in units {
            record.extend_from_slice(&unit.to_be_bytes());
        }
        record.extend_from_slice(&0u16.to_be_bytes());
        record.extend_from_slice(b"png ");
        record.extend_from_slice(&[0u8; 4]);
        record.extend_from_slice(&(data.len() as u64).to_be_bytes());
        record.push(0);
        record.extend_from_slice(data);
        while record.len() % 4 != 0 {
            record.push(0);
        }
        let record_len = (record.len() - 8) as u32;
        record[4..8].copy_from_slice(&record_len.to_be_bytes());
        payload.extend_from_slice(&record);
    }
    let mut block = Vec::with_capacity(payload.len() + 12);
    block.extend_from_slice(b"8BIMlnk2");
    block.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    block.extend_from_slice(&payload);
    block
}

fn insert_linked_files(bytes: &mut Vec<u8>, files: &[(String, Vec<u8>)]) -> Result<(), String> {
    if files.is_empty() {
        return Ok(());
    }
    let block = lnk2_block(files);
    let mut offset = 26usize;
    for _ in 0..2 {
        let len = bytes
            .get(offset..offset + 4)
            .map(read_be_u32)
            .ok_or_else(|| "psd: truncated header section".to_string())? as usize;
        offset = offset
            .checked_add(4 + len)
            .filter(|end| *end <= bytes.len())
            .ok_or_else(|| "psd: section runs past the file".to_string())?;
    }
    let section_len = bytes
        .get(offset..offset + 4)
        .map(read_be_u32)
        .ok_or_else(|| "psd: missing layer-and-mask section".to_string())?
        as usize;
    let insert_at = offset + 4 + section_len;
    if insert_at > bytes.len() {
        return Err("psd: layer-and-mask section runs past the file".into());
    }
    let new_len = section_len
        .checked_add(block.len())
        .ok_or_else(|| "psd: linked-file block is too large".to_string())?;
    bytes.splice(insert_at..insert_at, block.iter().copied());
    bytes[offset..offset + 4].copy_from_slice(&(new_len as u32).to_be_bytes());
    Ok(())
}

fn walk_import(
    doc: &mut Document,
    children: &[AgLayer],
    parent: Option<guazzo_core::document::LayerId>,
    trail: &str,
    warnings: &mut Vec<String>,
    linked: &HashMap<String, Vec<u8>>,
) -> Result<(), String> {
    for child in children {
        let name = child
            .additional_info
            .name
            .clone()
            .unwrap_or_else(|| "Layer".into());
        let path = if trail.is_empty() {
            name.clone()
        } else {
            format!("{trail} / {name}")
        };
        if let Some(kids) = &child.children {
            let id = match parent {
                Some(p) => doc.add_group_to(p, &name).map_err(|e| e.to_string())?,
                None => doc.add_group(&name),
            };
            if let Some(group) = doc.find_mut(id) {
                group.opacity = child.opacity.unwrap_or(1.0).clamp(0.0, 1.0);
                group.visible = !child.hidden.unwrap_or(false);
                group.blend_mode = blend_name(child.blend_mode.unwrap_or(BlendMode::PassThrough));
                group.pass_through = Some(matches!(
                    child.blend_mode,
                    None | Some(BlendMode::PassThrough)
                ));
                group.effects = child
                    .additional_info
                    .effects
                    .as_ref()
                    .and_then(effects_from_psd);
            }
            if child.additional_info.mask.is_some() {
                warnings.push(format!(
                    "{path}: group mask dropped — Guazzo groups have no mask"
                ));
            }
            walk_import(doc, kids, Some(id), &path, warnings, linked)?;
            continue;
        }

        if let Some(adjustment) = child.additional_info.adjustment.as_ref() {
            if let Some(spec) = adjustment_from_psd(adjustment) {
                let id = doc.add_adjust_layer(spec);
                let mut layer = doc.remove_layer(id).expect("adjustment layer just added");
                layer.name = name.clone();
                layer.opacity = child.opacity.unwrap_or(1.0).clamp(0.0, 1.0);
                layer.visible = !child.hidden.unwrap_or(false);
                layer.blend_mode = blend_name(child.blend_mode.unwrap_or(BlendMode::Normal));
                layer.clip_to_below = Some(child.clipping.unwrap_or(false));
                layer.effects = child
                    .additional_info
                    .effects
                    .as_ref()
                    .and_then(effects_from_psd);
                if let Some(mask) = child.additional_info.mask.as_ref() {
                    let pixels = mask.image_data.as_ref().or(mask.canvas.as_ref());
                    match pixels.and_then(|m| psd_mask_grid(m, doc.width, doc.height)) {
                        Some(grid) => layer.mask = Some(grid),
                        None => {
                            warnings.push(format!("{path}: adjustment layer mask is unreadable"))
                        }
                    }
                }
                doc.insert_layer(parent, layer, i64::MAX)
                    .map_err(|e| format!("psd: adjustment layer insert failed ({e})"))?;
                continue;
            }
        }

        if let Some(content) = child.additional_info.vector_fill.as_ref() {
            let has_mask = child.additional_info.mask.is_some();
            let has_effects = child
                .additional_info
                .effects
                .as_ref()
                .is_some_and(|fx| !fx.disabled.unwrap_or(false));
            if !has_mask && !has_effects {
                if let Some((colour, gradient)) = fill_from_psd(content) {
                    let id = doc.add_fill_layer(colour, &name, gradient, None);
                    let mut layer = doc.remove_layer(id).expect("fill layer just added");
                    layer.opacity = child.opacity.unwrap_or(1.0).clamp(0.0, 1.0);
                    layer.visible = !child.hidden.unwrap_or(false);
                    layer.blend_mode = blend_name(child.blend_mode.unwrap_or(BlendMode::Normal));
                    layer.clip_to_below = Some(child.clipping.unwrap_or(false));
                    doc.insert_layer(parent, layer, i64::MAX)
                        .map_err(|e| format!("psd: fill layer insert failed ({e})"))?;
                    continue;
                }
            }
        }

        let pixels = child.image_data.clone().or_else(|| child.canvas.clone());
        let mask = child
            .additional_info
            .mask
            .as_ref()
            .and_then(|m| m.image_data.clone().or_else(|| m.canvas.clone()));
        let text_data = child.additional_info.text.as_ref();
        let has_placed = child.additional_info.placed_layer.is_some();
        if pixels.is_none()
            && mask.is_none()
            && text_data.is_none()
            && !has_placed
            && child.additional_info.vector_mask.is_none()
        {
            if child.additional_info.adjustment.is_some()
                || child.additional_info.vector_fill.is_some()
                || child.additional_info.effects.is_some()
            {
                warnings.push(format!(
                    "{path}: live adjustment/effect/vector recipe is not imported"
                ));
            }
            continue;
        }
        let id = match parent {
            Some(p) => doc.add_layer_to(p, &name).map_err(|e| e.to_string())?,
            None => doc.add_layer(&name),
        };
        let left = child.left.unwrap_or(0.0).round() as i64;
        let top = child.top.unwrap_or(0.0).round() as i64;
        let (w, h) = (doc.width, doc.height);
        if let Some(layer) = doc.find_mut(id) {
            layer.opacity = child.opacity.unwrap_or(1.0).clamp(0.0, 1.0);
            layer.visible = !child.hidden.unwrap_or(false);
            layer.blend_mode = blend_name(child.blend_mode.unwrap_or(BlendMode::Normal));
            if let Some(pixels) = pixels {
                let bw = pixels.width as i64;
                let bh = pixels.height as i64;
                write_pixels_clipped(&mut layer.grid, left, top, bw, bh, &pixels.data, w, h);
            }
            if let Some(mask) = mask {
                bake_mask(layer, &mask, left, top, warnings, &path);
            }
            if let Some(text) = text_data {
                layer.text_data = recipe_from_psd_text(text, left, top);
            }
            if let Some(placed) = child.additional_info.placed_layer.as_ref() {
                match linked.get(&placed.id) {
                    Some(data) => match crate::codecs::decode_image(data) {
                        Ok(image) => {
                            layer.smart = Some(SmartSource {
                                width: image.width as i64,
                                height: image.height as i64,
                                data: image.rgba,
                            });
                        }
                        Err(err) => warnings.push(format!(
                            "{path}: smart-object source could not be decoded ({err})"
                        )),
                    },
                    None => warnings.push(format!(
                        "{path}: smart-object source is linked but not embedded"
                    )),
                }
            }
            layer.effects = child
                .additional_info
                .effects
                .as_ref()
                .and_then(effects_from_psd);
            layer.vector_paths = child
                .additional_info
                .vector_mask
                .as_ref()
                .map(vector_mask_to_json);
        }
        if child.additional_info.adjustment.is_some() {
            warnings.push(format!("{path}: adjustment recipe rasterised or skipped"));
        }
    }
    Ok(())
}

/// Decode a PSD layer mask into a live Guazzo layer mask. PSD luminance is
/// coverage (white reveals); Guazzo stores `255 - coverage` in the red channel.
fn psd_mask_grid(mask: &PixelData, doc_w: i64, doc_h: i64) -> Option<guazzo_core::tile::TileGrid> {
    let mw = mask.width as i64;
    let mh = mask.height as i64;
    if mw < 1 || mh < 1 || mask.data.len() < (mw * mh * 4) as usize {
        return None;
    }
    let mut grid = guazzo_core::tile::TileGrid::new(doc_w, doc_h).ok()?;
    let mut buf = vec![0u8; (doc_w * doc_h * 4) as usize];
    for y in 0..mh.min(doc_h) {
        for x in 0..mw.min(doc_w) {
            let src = ((y * mw + x) * 4) as usize;
            let stored = 255 - mask.data[src];
            let dst = ((y * doc_w + x) * 4) as usize;
            buf[dst..dst + 4].copy_from_slice(&[stored, stored, stored, 255]);
        }
    }
    grid.write_rect(0, 0, doc_w, doc_h, &buf).ok()?;
    Some(grid)
}

fn bake_mask(
    layer: &mut guazzo_core::document::Layer,
    mask: &PixelData,
    left: i64,
    top: i64,
    warnings: &mut Vec<String>,
    path: &str,
) {
    let mw = mask.width as i64;
    let mh = mask.height as i64;
    if mw < 1 || mh < 1 || mask.data.len() < (mw * mh * 4) as usize {
        warnings.push(format!("{path}: raster mask has no usable pixels"));
        return;
    }
    let w = mw.min(layer.grid.width() as i64 - left.max(0));
    let h = mh.min(layer.grid.height() as i64 - top.max(0));
    if w < 1 || h < 1 {
        return;
    }
    let mut buf = vec![0u8; (w * h * 4) as usize];
    if layer.grid.read_rect(left, top, w, h, &mut buf).is_err() {
        return;
    }
    for y in 0..h {
        for x in 0..w {
            let src = ((y * mw + x) * 4) as usize;
            let m = mask.data[src] as u32;
            let o = ((y * w + x) * 4) as usize;
            buf[o + 3] = ((buf[o + 3] as u32 * m + 127) / 255) as u8;
            if buf[o + 3] == 0 {
                buf[o] = 0;
                buf[o + 1] = 0;
                buf[o + 2] = 0;
            }
        }
    }
    let _ = layer.grid.write_rect(left, top, w, h, &buf);
}

#[allow(clippy::too_many_arguments)]
fn write_pixels_clipped(
    grid: &mut guazzo_core::tile::TileGrid,
    x: i64,
    y: i64,
    w: i64,
    h: i64,
    data: &[u8],
    doc_w: i64,
    doc_h: i64,
) {
    let x0 = x.max(0);
    let y0 = y.max(0);
    let x1 = (x + w).min(doc_w);
    let y1 = (y + h).min(doc_h);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let cw = x1 - x0;
    let ch = y1 - y0;
    let mut buf = vec![0u8; (cw * ch * 4) as usize];
    for row in 0..ch {
        let sy = (y0 - y + row) as usize;
        let sx = (x0 - x) as usize;
        let src = (sy * w as usize + sx) * 4;
        let dst = (row * cw) as usize * 4;
        let bytes = cw as usize * 4;
        if src + bytes <= data.len() {
            buf[dst..dst + bytes].copy_from_slice(&data[src..src + bytes]);
        }
    }
    let _ = grid.write_rect(x0, y0, cw, ch, &buf);
}

fn guard_budget(psd: &Psd) -> Result<(), String> {
    let mut layers = 0usize;
    let mut bytes = 0usize;
    fn walk(children: &[AgLayer], layers: &mut usize, bytes: &mut usize) -> Result<(), String> {
        for child in children {
            *layers += 1;
            if *layers > PSD_MAX_LAYERS {
                return Err(format!(
                    "psd: more than {PSD_MAX_LAYERS} layers exceed the import limit"
                ));
            }
            let w = (child.right.unwrap_or(0.0) - child.left.unwrap_or(0.0)).max(0.0) as usize;
            let h = (child.bottom.unwrap_or(0.0) - child.top.unwrap_or(0.0)).max(0.0) as usize;
            *bytes = bytes.saturating_add(w.saturating_mul(h).saturating_mul(4));
            if *bytes > PSD_MEMORY_LIMIT {
                return Err(format!(
                    "psd: layer data exceeds the {} GB import limit",
                    PSD_MEMORY_LIMIT / (1024 * 1024 * 1024)
                ));
            }
            if let Some(kids) = &child.children {
                walk(kids, layers, bytes)?;
            }
        }
        Ok(())
    }
    walk(
        psd.children.as_deref().unwrap_or(&[]),
        &mut layers,
        &mut bytes,
    )
}

/// Export a Document as PSD bytes. Groups, pixel layers, opacity, visibility,
/// blend modes, raster masks and basic live text (`TySh`) are written; other
/// live recipes are flattened.
pub fn document_to_psd(doc: &Document) -> Result<Vec<u8>, String> {
    document_to_psd_with_notes(doc).map(|(bytes, _notes)| bytes)
}

/// As `document_to_psd`, but also returns notes for features that had to be
/// flattened. Native export surfaces these to the user.
pub fn document_to_psd_with_notes(doc: &Document) -> Result<(Vec<u8>, Vec<String>), String> {
    let composite = || {
        doc.composite().ok().map(|data| PixelData {
            width: doc.width as u32,
            height: doc.height as u32,
            data,
        })
    };
    // A layer with no live PSD record (e.g. Desaturate, a placeholder colour
    // lookup, or a malformed gradient map) cannot be written as itself without
    // changing the picture. A non-destructive filter stack has no PSD record
    // either, so any layer carrying a recipe also needs the fallback.
    let mut notes = Vec::new();
    let flatten = doc.all_layers().into_iter().any(|id| {
        doc.find(id).is_some_and(|layer| {
            let no_adjust = layer.kind == LayerKind::Adjust
                && layer
                    .adjust
                    .as_ref()
                    .is_some_and(|spec| adjustment_to_psd(spec).is_none());
            let no_fill = layer.kind == LayerKind::Fill
                && layer
                    .fill
                    .as_ref()
                    .is_none_or(|fill| fill_to_psd(fill, layer.mask.is_some()).is_none());
            let filtered = !layer.filter_stack.is_empty();
            if (no_adjust || no_fill || filtered) && notes.len() < 40 {
                let reason = if filtered {
                    format!("filter stack on \"{}\"", layer.name)
                } else if no_adjust {
                    format!("adjustment on \"{}\"", layer.name)
                } else {
                    format!("fill on \"{}\"", layer.name)
                };
                notes.push(format!("PSD flattened {reason}"));
            }
            no_adjust || no_fill || filtered
        })
    });
    if flatten {
        let pixels =
            composite().ok_or_else(|| "psd: could not composite the document".to_string())?;
        let flat = AgLayer {
            additional_info: LayerAdditionalInfo {
                name: Some("Flattened".into()),
                ..Default::default()
            },
            top: Some(0.0),
            left: Some(0.0),
            bottom: Some(doc.height as f64),
            right: Some(doc.width as f64),
            blend_mode: Some(BlendMode::Normal),
            opacity: Some(1.0),
            hidden: Some(false),
            canvas: Some(pixels.clone()),
            ..Default::default()
        };
        let psd = Psd {
            width: doc.width as f64,
            height: doc.height as f64,
            channels: Some(4.0),
            bits_per_channel: Some(8.0),
            color_mode: Some(ColorMode::Rgb),
            children: Some(vec![flat]),
            canvas: Some(pixels),
            ..Default::default()
        };
        return Ok((ag_psd::write_psd(&psd, &WriteOptions::default()), notes));
    }
    let mut children = Vec::new();
    let mut links = Vec::new();
    for layer in &doc.layers {
        children.push(export_layer(layer, doc.width, doc.height, &mut links)?);
    }
    let psd = Psd {
        width: doc.width as f64,
        height: doc.height as f64,
        channels: Some(4.0),
        bits_per_channel: Some(8.0),
        color_mode: Some(ColorMode::Rgb),
        children: Some(children),
        canvas: composite(),
        ..Default::default()
    };
    let mut bytes = ag_psd::write_psd(&psd, &WriteOptions::default());
    insert_linked_files(&mut bytes, &links)?;
    Ok((bytes, notes))
}

fn export_layer(
    layer: &guazzo_core::document::Layer,
    doc_w: i64,
    doc_h: i64,
    links: &mut Vec<(String, Vec<u8>)>,
) -> Result<AgLayer, String> {
    let mut info = LayerAdditionalInfo {
        name: Some(layer.name.clone()),
        ..Default::default()
    };
    if let Some(meta) = &layer.text_data {
        info.text = text_recipe_to_psd(meta, 0.0, 0.0);
    }
    if let Some(fx) = &layer.effects {
        info.effects = Some(effects_to_psd(fx));
    }
    if let Some(spec) = &layer.adjust {
        info.adjustment = adjustment_to_psd(spec);
    }
    if layer.kind == LayerKind::Fill {
        if let Some(fill) = &layer.fill {
            info.vector_fill = fill_to_psd(fill, layer.mask.is_some());
        }
    }
    if let Some(smart) = &layer.smart {
        let id = format!("00000000-0000-0000-0000-{:012x}", layer.id);
        let png = crate::codecs::encode_png(&smart.data, smart.width as u32, smart.height as u32)?;
        links.push((id.clone(), png));
        info.placed_layer = Some(PlacedLayer {
            id,
            layer_type: Some(PlacedLayerType::Raster),
            transform: vec![
                0.0,
                0.0,
                doc_w as f64,
                0.0,
                doc_w as f64,
                doc_h as f64,
                0.0,
                doc_h as f64,
            ],
            width: Some(smart.width as f64),
            height: Some(smart.height as f64),
            ..Default::default()
        });
    }
    if let Some(mask) = &layer.mask {
        let mut data = vec![0u8; (doc_w * doc_h * 4) as usize];
        mask.read_rect(0, 0, doc_w, doc_h, &mut data)
            .map_err(|e| format!("psd: mask export failed ({e})"))?;
        for px in data.chunks_exact_mut(4) {
            // PSD masks are white=reveal; Guazzo layer masks store inverse coverage.
            let m = 255 - px[0];
            px.copy_from_slice(&[m, m, m, 255]);
        }
        info.mask = Some(LayerMaskData {
            top: Some(0.0),
            left: Some(0.0),
            bottom: Some(doc_h as f64),
            right: Some(doc_w as f64),
            default_color: Some(0.0),
            image_data: Some(PixelData {
                width: doc_w as u32,
                height: doc_h as u32,
                data,
            }),
            ..Default::default()
        });
    }
    let mut children = Vec::new();
    if layer.kind == LayerKind::Group {
        for child in &layer.children {
            children.push(export_layer(child, doc_w, doc_h, links)?);
        }
    }
    let canvas = if layer.kind == LayerKind::Pixel {
        let mut data = vec![0u8; (doc_w * doc_h * 4) as usize];
        layer
            .grid
            .read_rect(0, 0, doc_w, doc_h, &mut data)
            .map_err(|e| format!("psd: layer export failed ({e})"))?;
        Some(PixelData {
            width: doc_w as u32,
            height: doc_h as u32,
            data,
        })
    } else {
        None
    };
    info.vector_mask = layer.vector_paths.as_ref().and_then(vector_mask_from_json);
    Ok(AgLayer {
        additional_info: info,
        top: Some(0.0),
        left: Some(0.0),
        bottom: Some(doc_h as f64),
        right: Some(doc_w as f64),
        blend_mode: Some(parse_blend(&layer.blend_mode)),
        opacity: Some(layer.opacity.clamp(0.0, 1.0)),
        hidden: Some(!layer.visible),
        clipping: layer.clip_to_below,
        canvas,
        image_data: None,
        children: if layer.kind == LayerKind::Group {
            Some(children)
        } else {
            None
        },
        ..Default::default()
    })
}

fn spec_num(spec: &serde_json::Value, key: &str, fallback: f64) -> f64 {
    spec.get(key)
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(fallback)
}

fn colour_from_json(value: &serde_json::Value) -> Color {
    let c = value.as_array().cloned().unwrap_or_default();
    Color::Rgb(Rgb {
        r: c.first().and_then(serde_json::Value::as_f64).unwrap_or(0.0),
        g: c.get(1).and_then(serde_json::Value::as_f64).unwrap_or(0.0),
        b: c.get(2).and_then(serde_json::Value::as_f64).unwrap_or(0.0),
    })
}

fn levels_channel_from_json(value: &serde_json::Value) -> LevelsAdjustmentChannel {
    LevelsAdjustmentChannel {
        shadow_input: spec_num(value, "inBlack", 0.0),
        highlight_input: spec_num(value, "inWhite", 255.0),
        midtone_input: spec_num(value, "gamma", 1.0),
        shadow_output: spec_num(value, "outBlack", 0.0),
        highlight_output: spec_num(value, "outWhite", 255.0),
    }
}

fn curves_channel_from_json(value: &serde_json::Value) -> Vec<CurvesPoint> {
    value
        .as_array()
        .map(|points| {
            points
                .iter()
                .map(|p| CurvesPoint {
                    input: spec_num(p, "x", 0.0),
                    output: spec_num(p, "y", 0.0),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A live Photoshop colour-content record for a solid fill layer. Gradient
/// vector content writing is a stub in `ag-psd` 0.3.0 (it returns a strict
/// violation), and patterns have no Guazzo record, so both fall back to the
/// flattened-image path in `document_to_psd` — the original exporter's rule
/// for a layer with no live PSD record.
fn fill_to_psd(fill: &Fill, has_mask: bool) -> Option<VectorContent> {
    if has_mask || fill.pattern.is_some() {
        return None;
    }
    if let Some(gradient) = &fill.gradient {
        let stops = gradient
            .stops
            .iter()
            .map(|s| ColorStop {
                color: Color::Rgb(Rgb {
                    r: s.color[0] as f64,
                    g: s.color[1] as f64,
                    b: s.color[2] as f64,
                }),
                location: s.at.clamp(0.0, 1.0),
                midpoint: 0.5,
            })
            .collect::<Vec<_>>();
        if stops.len() < 2 {
            return None;
        }
        let style = if matches!(
            gradient.kind,
            guazzo_core::fillgradient::FillGradientType::Radial
        ) {
            GradientStyle::Radial
        } else {
            GradientStyle::Linear
        };
        return Some(VectorContent::SolidGradient {
            gradient: EffectSolidGradient {
                name: "Guazzo gradient".to_string(),
                smoothness: Some(1.0),
                color_stops: stops,
                opacity_stops: vec![
                    OpacityStop {
                        opacity: 1.0,
                        location: 0.0,
                        midpoint: 0.5,
                    },
                    OpacityStop {
                        opacity: 1.0,
                        location: 1.0,
                        midpoint: 0.5,
                    },
                ],
            },
            extra: ExtraGradientInfo {
                style: Some(style),
                // Omit `Scl` so Photoshop uses its 100 % default; writing an
                // explicit percentage is not read back consistently by ag-psd.
                scale: None,
                // Photoshop measures the angle counter-clockwise from +x.
                angle: Some((360.0 - gradient.angle) % 360.0),
                reverse: Some(false),
                ..Default::default()
            },
        });
    }
    let [r, g, b] = fill.color;
    Some(VectorContent::Color(Color::Rgb(Rgb {
        r: r as f64,
        g: g as f64,
        b: b as f64,
    })))
}

/// The inverse of `fill_to_psd`: a supported Photoshop colour-content record,
/// or None when the fill cannot be carried live (pattern, scaled/offset
/// gradient, transparency stops, non-linear/radial style).
fn fill_from_psd(content: &VectorContent) -> Option<([u8; 3], Option<serde_json::Value>)> {
    match content {
        VectorContent::Color(colour) => {
            let (r, g, b) = match colour {
                Color::Rgb(c) => (c.r, c.g, c.b),
                Color::Rgba(c) => (c.r, c.g, c.b),
                Color::Grayscale(c) => (c.k, c.k, c.k),
                _ => return None,
            };
            let byte = |v: f64| v.round().clamp(0.0, 255.0) as u8;
            Some(([byte(r), byte(g), byte(b)], None))
        }
        VectorContent::SolidGradient { gradient, extra } => {
            let style = extra.style?;
            if !matches!(style, GradientStyle::Linear | GradientStyle::Radial) {
                return None;
            }
            if extra.scale.is_some_and(|s| (s - 1.0).abs() > 1e-6) {
                return None;
            }
            if extra
                .offset
                .as_ref()
                .is_some_and(|o| o.x.abs() > 1e-6 || o.y.abs() > 1e-6)
            {
                return None;
            }
            if gradient.opacity_stops.iter().any(|s| s.opacity < 0.999) {
                return None;
            }
            let mut stops = gradient
                .color_stops
                .iter()
                .filter_map(|s| {
                    let (r, g, b) = match &s.color {
                        Color::Rgb(c) => (c.r, c.g, c.b),
                        Color::Rgba(c) => (c.r, c.g, c.b),
                        Color::Grayscale(c) => (c.k, c.k, c.k),
                        _ => return None,
                    };
                    Some(serde_json::json!({
                        "at": s.location.clamp(0.0, 1.0),
                        "color": [r.round().clamp(0.0, 255.0), g.round().clamp(0.0, 255.0), b.round().clamp(0.0, 255.0)],
                    }))
                })
                .collect::<Vec<_>>();
            if stops.len() < 2 {
                return None;
            }
            if extra.reverse.unwrap_or(false) {
                stops.reverse();
            }
            let angle = ((360.0 - extra.angle.unwrap_or(0.0)) % 360.0 + 360.0) % 360.0;
            let kind = if matches!(style, GradientStyle::Radial) {
                "radial"
            } else {
                "linear"
            };
            Some((
                [0, 0, 0],
                Some(serde_json::json!({"type": kind, "angle": angle, "stops": stops})),
            ))
        }
        _ => None,
    }
}

fn adjustment_to_psd(spec: &serde_json::Value) -> Option<AdjustmentLayer> {
    let kind = spec.get("kind").and_then(serde_json::Value::as_str)?;
    match kind {
        "brightness-contrast" => Some(AdjustmentLayer::Brightness(BrightnessAdjustment {
            brightness: Some(spec_num(spec, "brightness", 0.0)),
            contrast: Some(spec_num(spec, "contrast", 0.0)),
            use_legacy: Some(false),
            ..Default::default()
        })),
        "levels" => {
            let base = spec.get("levels").cloned().unwrap_or_default();
            let channels = spec.get("levelsChannels");
            let rgb = levels_channel_from_json(&base);
            Some(AdjustmentLayer::Levels(LevelsAdjustment {
                rgb: Some(rgb),
                red: channels
                    .and_then(|c| c.get("r"))
                    .map(levels_channel_from_json),
                green: channels
                    .and_then(|c| c.get("g"))
                    .map(levels_channel_from_json),
                blue: channels
                    .and_then(|c| c.get("b"))
                    .map(levels_channel_from_json),
                ..Default::default()
            }))
        }
        "curves" => {
            let c = spec.get("curves");
            let rgb = c.and_then(|v| v.get("rgb")).cloned().unwrap_or_default();
            Some(AdjustmentLayer::Curves(CurvesAdjustment {
                rgb: Some(curves_channel_from_json(&rgb)),
                red: c.and_then(|v| v.get("r")).map(curves_channel_from_json),
                green: c.and_then(|v| v.get("g")).map(curves_channel_from_json),
                blue: c.and_then(|v| v.get("b")).map(curves_channel_from_json),
                ..Default::default()
            }))
        }
        "exposure" => Some(AdjustmentLayer::Exposure(ExposureAdjustment {
            exposure: Some(spec_num(spec, "stops", 0.0)),
            offset: Some(spec_num(spec, "exposureOffset", 0.0)),
            gamma: Some(spec_num(spec, "exposureGamma", 1.0)),
            ..Default::default()
        })),
        "vibrance" => Some(AdjustmentLayer::Vibrance(VibranceAdjustment {
            vibrance: Some(spec_num(spec, "amount", 0.0)),
            saturation: Some(spec_num(spec, "vibranceSaturation", 0.0)),
        })),
        "hue-sat" => {
            if spec.get("colorize").and_then(serde_json::Value::as_bool) == Some(true) {
                return None;
            }
            let band = |key: &str| {
                spec.get("hueRanges")
                    .and_then(|r| r.get(key))
                    .and_then(serde_json::Value::as_object)
                    .map(|v| HueSaturationAdjustmentChannel {
                        a: spec_num(&serde_json::Value::Object(v.clone()), "a", 0.0),
                        b: spec_num(&serde_json::Value::Object(v.clone()), "b", 0.0),
                        c: spec_num(&serde_json::Value::Object(v.clone()), "c", 0.0),
                        d: spec_num(&serde_json::Value::Object(v.clone()), "d", 0.0),
                        hue: spec_num(&serde_json::Value::Object(v.clone()), "hue", 0.0),
                        saturation: spec_num(
                            &serde_json::Value::Object(v.clone()),
                            "saturation",
                            0.0,
                        ),
                        lightness: spec_num(
                            &serde_json::Value::Object(v.clone()),
                            "lightness",
                            0.0,
                        ),
                    })
            };
            Some(AdjustmentLayer::HueSaturation(HueSaturationAdjustment {
                master: Some(HueSaturationAdjustmentChannel {
                    hue: spec_num(spec, "hue", 0.0),
                    saturation: spec_num(spec, "saturation", 0.0),
                    lightness: spec_num(spec, "lightness", 0.0),
                    ..Default::default()
                }),
                reds: band("reds"),
                yellows: band("yellows"),
                greens: band("greens"),
                cyans: band("cyans"),
                blues: band("blues"),
                magentas: band("magentas"),
                ..Default::default()
            }))
        }
        "color-balance" => {
            let cb = spec.get("colorBalance")?;
            let triple = |key: &str| {
                let v = cb.get(key);
                ColorBalanceValues {
                    cyan_red: v.map_or(0.0, |v| spec_num(v, "r", 0.0)),
                    magenta_green: v.map_or(0.0, |v| spec_num(v, "g", 0.0)),
                    yellow_blue: v.map_or(0.0, |v| spec_num(v, "b", 0.0)),
                }
            };
            Some(AdjustmentLayer::ColorBalance(ColorBalanceAdjustment {
                shadows: Some(triple("shadows")),
                midtones: Some(triple("midtones")),
                highlights: Some(triple("highlights")),
                preserve_luminosity: Some(
                    cb.get("preserveLuminosity")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(true),
                ),
            }))
        }
        "black-white" => {
            let bw = spec.get("blackWhite").cloned().unwrap_or_default();
            let tint = spec.get("blackWhiteTint");
            Some(AdjustmentLayer::BlackAndWhite(BlackAndWhiteAdjustment {
                reds: Some(spec_num(&bw, "r", 40.0)),
                yellows: Some(spec_num(&bw, "y", 20.0)),
                greens: Some(spec_num(&bw, "g", 60.0)),
                cyans: Some(spec_num(&bw, "c", 60.0)),
                blues: Some(spec_num(&bw, "b", 40.0)),
                magentas: Some(spec_num(&bw, "m", 40.0)),
                use_tint: Some(tint.is_some()),
                tint_color: tint.map(colour_from_json),
                ..Default::default()
            }))
        }
        "photo-filter" => {
            let pf = spec.get("photoFilter").cloned().unwrap_or_default();
            Some(AdjustmentLayer::PhotoFilter(PhotoFilterAdjustment {
                color: Some(colour_from_json(
                    pf.get("color").unwrap_or(&serde_json::Value::Null),
                )),
                density: Some(spec_num(&pf, "density", 25.0)),
                preserve_luminosity: Some(
                    pf.get("preserveLuminosity")
                        .and_then(serde_json::Value::as_bool)
                        .unwrap_or(true),
                ),
            }))
        }
        "invert" => Some(AdjustmentLayer::Invert(InvertAdjustment)),
        "posterize" => Some(AdjustmentLayer::Posterize(PosterizeAdjustment {
            levels: Some(spec_num(spec, "posterizeLevels", 4.0)),
        })),
        "threshold" => Some(AdjustmentLayer::Threshold(ThresholdAdjustment {
            level: Some(spec_num(spec, "thresholdLevel", 128.0)),
        })),
        "gradient-map" => {
            let stops = spec.get("map").and_then(serde_json::Value::as_array)?;
            Some(AdjustmentLayer::GradientMap(GradientMapAdjustment {
                name: Some("Guazzo Gradient".into()),
                gradient_type: GradientMapType::Solid,
                dither: Some(false),
                reverse: Some(false),
                method: Some(ag_psd::psd::InterpolationMethod::Linear),
                smoothness: Some(1.0),
                color_stops: Some(
                    stops
                        .iter()
                        .map(|s| ColorStop {
                            color: colour_from_json(
                                s.get("color").unwrap_or(&serde_json::Value::Null),
                            ),
                            location: spec_num(s, "pos", 0.0),
                            midpoint: 0.5,
                        })
                        .collect(),
                ),
                opacity_stops: None,
                roughness: None,
                color_model: None,
                random_seed: None,
                restrict_colors: None,
                add_transparency: None,
                min: None,
                max: None,
            }))
        }
        "channel-mixer" => {
            let m = spec.get("mixer")?;
            let channel = |key: &str| {
                let v = m.get(key)?;
                Some(ChannelMixerChannel {
                    red: spec_num(v, "r", 0.0),
                    green: spec_num(v, "g", 0.0),
                    blue: spec_num(v, "b", 0.0),
                    constant: spec_num(v, "constant", 0.0),
                })
            };
            Some(AdjustmentLayer::ChannelMixer(ChannelMixerAdjustment {
                monochrome: Some(m.get("gray").is_some()),
                red: channel("red"),
                green: channel("green"),
                blue: channel("blue"),
                gray: channel("gray"),
                ..Default::default()
            }))
        }
        "selective-colour" => {
            let settings: SelectiveSettings =
                serde_json::from_value(spec.get("selective")?.clone()).ok()?;
            let range = |i: usize| {
                let o = &settings.ranges[i];
                Cmyk {
                    c: o.c,
                    m: o.m,
                    y: o.y,
                    k: o.k,
                }
            };
            Some(AdjustmentLayer::SelectiveColor(SelectiveColorAdjustment {
                mode: Some(match settings.mode {
                    SelectiveMode::Relative => SelectiveColorMode::Relative,
                    SelectiveMode::Absolute => SelectiveColorMode::Absolute,
                }),
                reds: Some(range(0)),
                yellows: Some(range(1)),
                greens: Some(range(2)),
                cyans: Some(range(3)),
                blues: Some(range(4)),
                magentas: Some(range(5)),
                whites: Some(range(6)),
                neutrals: Some(range(7)),
                blacks: Some(range(8)),
            }))
        }
        "color-lookup" => {
            let table: LookupTable = serde_json::from_value(spec.get("lookup")?.clone()).ok()?;
            if table.size < 2 {
                return None;
            }
            let data = table.cube_text().into_bytes();
            Some(AdjustmentLayer::ColorLookup(ColorLookupAdjustment {
                lookup_type: Some(ColorLookupType::Lut3D),
                name: Some(table.name.clone()),
                lut_format: Some(LutFormat::Cube),
                data_order: Some(RgbBgrOrder::Rgb),
                table_order: Some(RgbBgrOrder::Rgb),
                lut3d_file_data: Some(data),
                lut3d_file_name: Some(format!("{}.cube", table.name)),
                ..Default::default()
            }))
        }
        _ => None,
    }
}

fn colour_json(colour: &Color) -> serde_json::Value {
    let (r, g, b) = match colour {
        Color::Rgb(c) => (c.r, c.g, c.b),
        Color::Rgba(c) => (c.r, c.g, c.b),
        Color::Grayscale(c) => (c.k, c.k, c.k),
        _ => (0.0, 0.0, 0.0),
    };
    serde_json::json!([r, g, b])
}

fn levels_json(channel: &LevelsAdjustmentChannel) -> serde_json::Value {
    serde_json::json!({
        "inBlack": channel.shadow_input,
        "inWhite": channel.highlight_input,
        "gamma": channel.midtone_input,
        "outBlack": channel.shadow_output,
        "outWhite": channel.highlight_output,
    })
}

fn curves_json(points: &[CurvesPoint]) -> serde_json::Value {
    serde_json::Value::Array(
        points
            .iter()
            .map(|p| serde_json::json!({"x": p.input, "y": p.output}))
            .collect(),
    )
}

fn cmyk_json(cmyk: &Cmyk) -> CmykOffsets {
    CmykOffsets {
        c: cmyk.c,
        m: cmyk.m,
        y: cmyk.y,
        k: cmyk.k,
    }
}

fn adjustment_from_psd(adjustment: &AdjustmentLayer) -> Option<serde_json::Value> {
    match adjustment {
        AdjustmentLayer::Brightness(a) => Some(serde_json::json!({
            "kind": "brightness-contrast",
            "brightness": a.brightness.unwrap_or(0.0),
            "contrast": a.contrast.unwrap_or(0.0),
        })),
        AdjustmentLayer::Levels(a) => {
            let rgb = a.rgb.clone().unwrap_or_default();
            let mut spec = serde_json::json!({"kind": "levels", "levels": levels_json(&rgb)});
            let is_identity = |c: &LevelsAdjustmentChannel| {
                c.shadow_input == 0.0
                    && c.highlight_input == 255.0
                    && c.shadow_output == 0.0
                    && c.highlight_output == 255.0
                    && (c.midtone_input - 1.0).abs() < 1e-9
            };
            let mut channels = serde_json::Map::new();
            for (key, channel) in [("r", &a.red), ("g", &a.green), ("b", &a.blue)] {
                if let Some(channel) = channel {
                    if !is_identity(channel) {
                        channels.insert(key.into(), levels_json(channel));
                    }
                }
            }
            if !channels.is_empty() {
                spec["levelsChannels"] = serde_json::Value::Object(channels);
            }
            Some(spec)
        }
        AdjustmentLayer::Curves(a) => {
            let mut curves = serde_json::Map::new();
            if let Some(rgb) = &a.rgb {
                if !rgb.is_empty() {
                    curves.insert("rgb".into(), curves_json(rgb));
                }
            }
            for (key, channel) in [("r", &a.red), ("g", &a.green), ("b", &a.blue)] {
                if let Some(points) = channel {
                    if !points.is_empty() {
                        curves.insert(key.into(), curves_json(points));
                    }
                }
            }
            Some(serde_json::json!({"kind": "curves", "curves": curves}))
        }
        AdjustmentLayer::Exposure(a) => Some(serde_json::json!({
            "kind": "exposure",
            "stops": a.exposure.unwrap_or(0.0),
            "exposureOffset": a.offset.unwrap_or(0.0),
            "exposureGamma": a.gamma.unwrap_or(1.0),
        })),
        AdjustmentLayer::Vibrance(a) => Some(serde_json::json!({
            "kind": "vibrance",
            "amount": a.vibrance.unwrap_or(0.0),
            "vibranceSaturation": a.saturation.unwrap_or(0.0),
        })),
        AdjustmentLayer::HueSaturation(a) => {
            let m = a.master.clone().unwrap_or_default();
            let band = |c: &Option<HueSaturationAdjustmentChannel>| {
                c.as_ref().map(|c| {
                    serde_json::json!({
                        "a": c.a, "b": c.b, "c": c.c, "d": c.d,
                        "hue": c.hue, "saturation": c.saturation, "lightness": c.lightness,
                    })
                })
            };
            let ranges = serde_json::json!({
                "reds": band(&a.reds),
                "yellows": band(&a.yellows),
                "greens": band(&a.greens),
                "cyans": band(&a.cyans),
                "blues": band(&a.blues),
                "magentas": band(&a.magentas),
            });
            let mut out = serde_json::json!({
                "kind": "hue-sat",
                "hue": m.hue,
                "saturation": m.saturation,
                "lightness": m.lightness,
            });
            if ranges
                .as_object()
                .is_some_and(|r| r.values().any(|v| !v.is_null()))
            {
                out["hueRanges"] = ranges;
            }
            Some(out)
        }
        AdjustmentLayer::ColorBalance(a) => {
            let triple = |v: &Option<ColorBalanceValues>| {
                let v = v.clone().unwrap_or_default();
                serde_json::json!({"r": v.cyan_red, "g": v.magenta_green, "b": v.yellow_blue})
            };
            Some(serde_json::json!({
                "kind": "color-balance",
                "colorBalance": {
                    "shadows": triple(&a.shadows),
                    "midtones": triple(&a.midtones),
                    "highlights": triple(&a.highlights),
                    "preserveLuminosity": a.preserve_luminosity.unwrap_or(true),
                },
            }))
        }
        AdjustmentLayer::BlackAndWhite(a) => {
            let mut spec = serde_json::json!({
                "kind": "black-white",
                "blackWhite": {
                    "r": a.reds.unwrap_or(40.0),
                    "y": a.yellows.unwrap_or(20.0),
                    "g": a.greens.unwrap_or(60.0),
                    "c": a.cyans.unwrap_or(60.0),
                    "b": a.blues.unwrap_or(40.0),
                    "m": a.magentas.unwrap_or(40.0),
                },
            });
            if a.use_tint.unwrap_or(false) {
                if let Some(tint) = &a.tint_color {
                    spec["blackWhiteTint"] = colour_json(tint);
                }
            }
            Some(spec)
        }
        AdjustmentLayer::PhotoFilter(a) => Some(serde_json::json!({
            "kind": "photo-filter",
            "photoFilter": {
                "color": a.color.as_ref().map(colour_json).unwrap_or(serde_json::json!([236, 138, 0])),
                "density": a.density.unwrap_or(25.0),
                "preserveLuminosity": a.preserve_luminosity.unwrap_or(true),
            },
        })),
        AdjustmentLayer::Invert(_) => Some(serde_json::json!({"kind": "invert"})),
        AdjustmentLayer::Posterize(a) => Some(serde_json::json!({
            "kind": "posterize",
            "posterizeLevels": a.levels.unwrap_or(4.0),
        })),
        AdjustmentLayer::Threshold(a) => Some(serde_json::json!({
            "kind": "threshold",
            "thresholdLevel": a.level.unwrap_or(128.0),
        })),
        AdjustmentLayer::GradientMap(a) => {
            let stops = a.color_stops.clone().unwrap_or_default();
            Some(serde_json::json!({
                "kind": "gradient-map",
                "map": stops
                    .iter()
                    .map(|s| serde_json::json!({"pos": s.location, "color": colour_json(&s.color)}))
                    .collect::<Vec<_>>(),
            }))
        }
        AdjustmentLayer::ChannelMixer(a) => {
            let channel = |v: &Option<ChannelMixerChannel>| {
                let v = v.clone().unwrap_or_default();
                serde_json::json!({"r": v.red, "g": v.green, "b": v.blue, "constant": v.constant})
            };
            let mut mixer = serde_json::json!({
                "red": channel(&a.red),
                "green": channel(&a.green),
                "blue": channel(&a.blue),
            });
            if a.monochrome.unwrap_or(false) {
                mixer["gray"] = channel(&a.gray);
            }
            Some(serde_json::json!({"kind": "channel-mixer", "mixer": mixer}))
        }
        AdjustmentLayer::SelectiveColor(a) => {
            let range = |v: &Option<Cmyk>| cmyk_json(&v.unwrap_or_default());
            let settings = SelectiveSettings {
                mode: match a.mode.unwrap_or(SelectiveColorMode::Relative) {
                    SelectiveColorMode::Relative => SelectiveMode::Relative,
                    SelectiveColorMode::Absolute => SelectiveMode::Absolute,
                },
                ranges: [
                    range(&a.reds),
                    range(&a.yellows),
                    range(&a.greens),
                    range(&a.cyans),
                    range(&a.blues),
                    range(&a.magentas),
                    range(&a.whites),
                    range(&a.neutrals),
                    range(&a.blacks),
                ],
            };
            serde_json::to_value(settings).ok().map(
                |selective| serde_json::json!({"kind": "selective-colour", "selective": selective}),
            )
        }
        AdjustmentLayer::ColorLookup(a) => {
            let data = a.lut3d_file_data.as_ref()?;
            if data.len() > 16 * 1024 * 1024 {
                return None;
            }
            let text = std::str::from_utf8(data).ok()?;
            let fallback = a
                .name
                .clone()
                .or_else(|| a.lut3d_file_name.clone())
                .unwrap_or_else(|| "Lookup".into());
            let table = LookupTable::parse(text, &fallback).table?;
            Some(serde_json::json!({"kind": "color-lookup", "lookup": table}))
        }
    }
}

fn recipe_from_psd_text(text: &LayerTextData, left: i64, top: i64) -> Option<serde_json::Value> {
    if text.text.is_empty() {
        return None;
    }
    let base = text.style.clone().unwrap_or_default();
    let font = base
        .font
        .as_ref()
        .map(|f| f.name.clone())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Arial".into());
    let size = base.font_size.unwrap_or(48.0).clamp(1.0, 1000.0);
    let colour: [u8; 3] = match base.fill_color {
        Some(Color::Rgb(rgb)) => [
            rgb.r.clamp(0.0, 255.0) as u8,
            rgb.g.clamp(0.0, 255.0) as u8,
            rgb.b.clamp(0.0, 255.0) as u8,
        ],
        _ => [0, 0, 0],
    };
    let align = match text.paragraph_style.as_ref().and_then(|p| p.justification) {
        Some(Justification::Center | Justification::JustifyCenter) => "center",
        Some(Justification::Right | Justification::JustifyRight) => "right",
        _ => "left",
    };

    let styled: Vec<(char, TextStyle)> = if let Some(runs) = &text.style_runs {
        let mut out = Vec::new();
        let mut idx = 0usize;
        let mut remaining = runs
            .first()
            .map(|r| r.length.max(0.0) as usize)
            .unwrap_or(0);
        for ch in text.text.chars() {
            while idx < runs.len() && remaining == 0 {
                idx += 1;
                if idx < runs.len() {
                    remaining = runs[idx].length.max(0.0) as usize;
                }
            }
            let style = runs
                .get(idx)
                .map(|r| r.style.clone())
                .unwrap_or_else(|| base.clone());
            out.push((ch, style));
            let units = ch.len_utf16();
            remaining = remaining.saturating_sub(units);
        }
        out
    } else {
        text.text.chars().map(|c| (c, base.clone())).collect()
    };

    let mut lines: Vec<Vec<serde_json::Value>> = vec![Vec::new()];
    let mut current_text = String::new();
    let mut current_style: Option<TextStyle> = None;
    let flush = |lines: &mut Vec<Vec<serde_json::Value>>,
                 current_text: &mut String,
                 current_style: &mut Option<TextStyle>| {
        if current_text.is_empty() {
            return;
        }
        let style = current_style.take().unwrap_or_default();
        lines.last_mut().unwrap().push(serde_json::json!({
            "text": std::mem::take(current_text),
            "bold": style.faux_bold.unwrap_or(false),
            "italic": style.faux_italic.unwrap_or(false),
            "underline": style.underline.unwrap_or(false),
            "strike": style.strikethrough.unwrap_or(false),
            "font": style.font.as_ref().map(|f| f.name.clone()).unwrap_or(font.clone()),
            "size": psd_style_size(&style, size),
            "color": psd_style_colour(&style, colour)
        }));
    };
    for (ch, style) in styled {
        if ch == '\n' {
            flush(&mut lines, &mut current_text, &mut current_style);
            lines.push(Vec::new());
            continue;
        }
        if current_style.is_none() {
            current_style = Some(style);
            current_text.push(ch);
            continue;
        }
        let same = {
            let cur = current_style.as_ref().unwrap();
            cur.faux_bold == style.faux_bold
                && cur.faux_italic == style.faux_italic
                && cur.underline == style.underline
                && cur.strikethrough == style.strikethrough
                && cur.font.as_ref().map(|f| &f.name) == style.font.as_ref().map(|f| &f.name)
                && (psd_style_size(cur, size) - psd_style_size(&style, size)).abs() < 0.01
                && psd_style_colour(cur, colour) == psd_style_colour(&style, colour)
        };
        if same {
            current_text.push(ch);
        } else {
            flush(&mut lines, &mut current_text, &mut current_style);
            current_style = Some(style);
            current_text.push(ch);
        }
    }
    flush(&mut lines, &mut current_text, &mut current_style);

    let x = text.left.unwrap_or(left as f64);
    let y = text.top.unwrap_or(top as f64);
    let w = text
        .right
        .map(|r| r - x)
        .filter(|v| *v >= 1.0)
        .unwrap_or_else(|| {
            text.bounds
                .as_ref()
                .map(|b| b.right.value - b.left.value)
                .unwrap_or(0.0)
        });
    let h = text
        .bottom
        .map(|b| b - y)
        .filter(|v| *v >= 1.0)
        .unwrap_or(0.0);
    let mut meta = serde_json::json!({
        "lines": lines,
        "x": x,
        "y": y,
        "w": w.max(1.0),
        "h": h.max(1.0),
        "size": size,
        "color": colour,
        "align": align
    });
    let is_box = matches!(text.shape_type, Some(TextShapeType::Box)) || text.box_bounds.is_some();
    if is_box && w > 1.0 {
        meta["wrap"] = serde_json::json!(w);
    }
    Some(meta)
}

fn text_colour(value: &serde_json::Value) -> [u8; 3] {
    let mut out = [0u8; 3];
    if let Some(arr) = value.as_array() {
        for (i, slot) in out.iter_mut().enumerate() {
            *slot = arr
                .get(i)
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0)
                .clamp(0.0, 255.0) as u8;
        }
    }
    out
}

fn psd_style_size(style: &TextStyle, fallback: f64) -> f64 {
    style
        .font_size
        .filter(|v| v.is_finite() && *v >= 1.0)
        .unwrap_or(fallback)
        .clamp(1.0, 1000.0)
}

fn psd_style_colour(style: &TextStyle, fallback: [u8; 3]) -> [u8; 3] {
    match style.fill_color.as_ref() {
        Some(Color::Rgb(rgb)) => [
            rgb.r.clamp(0.0, 255.0).round() as u8,
            rgb.g.clamp(0.0, 255.0).round() as u8,
            rgb.b.clamp(0.0, 255.0).round() as u8,
        ],
        Some(Color::Rgba(rgba)) => [
            rgba.r.clamp(0.0, 255.0).round() as u8,
            rgba.g.clamp(0.0, 255.0).round() as u8,
            rgba.b.clamp(0.0, 255.0).round() as u8,
        ],
        Some(Color::Grayscale(gray)) => {
            let v = gray.k.clamp(0.0, 255.0).round() as u8;
            [v, v, v]
        }
        _ => fallback,
    }
}

fn text_segment_size(_meta: &serde_json::Value, seg: &serde_json::Value, size: f64) -> f64 {
    seg.get("size")
        .and_then(|v| v.as_f64())
        .filter(|v| v.is_finite() && *v >= 1.0)
        .unwrap_or(size)
        .clamp(1.0, 1000.0)
}

fn text_segment_colour(meta: &serde_json::Value, seg: &serde_json::Value) -> [u8; 3] {
    match seg.get("color") {
        Some(value) if value.is_array() => text_colour(value),
        _ => text_colour(meta.get("color").unwrap_or(&serde_json::Value::Null)),
    }
}

fn text_run_style(meta: &serde_json::Value, seg: &serde_json::Value, size: f64) -> TextStyle {
    let colour = text_segment_colour(meta, seg);
    let size = text_segment_size(meta, seg, size);
    let font = seg
        .get("font")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Arial");
    TextStyle {
        font: Some(Font {
            name: font.to_string(),
            script: Some(0.0),
            font_type: Some(0.0),
            synthetic: Some(0.0),
        }),
        font_size: Some(size.max(1.0)),
        faux_bold: Some(seg.get("bold").and_then(|v| v.as_bool()).unwrap_or(false)),
        faux_italic: Some(seg.get("italic").and_then(|v| v.as_bool()).unwrap_or(false)),
        underline: Some(
            seg.get("underline")
                .and_then(|v| v.as_bool())
                .unwrap_or(false),
        ),
        strikethrough: Some(seg.get("strike").and_then(|v| v.as_bool()).unwrap_or(false)),
        fill_color: Some(Color::Rgb(Rgb {
            r: colour[0] as f64,
            g: colour[1] as f64,
            b: colour[2] as f64,
        })),
        ..Default::default()
    }
}

fn ag_colour(colour: &EffectColour) -> Color {
    Color::Rgb(Rgb {
        r: colour.r.clamp(0.0, 255.0),
        g: colour.g.clamp(0.0, 255.0),
        b: colour.b.clamp(0.0, 255.0),
    })
}

fn ag_units(value: f64) -> UnitsValue {
    UnitsValue {
        units: Units::Pixels,
        value: value.max(0.0),
    }
}

fn ag_shadow(shadow: &EffectShadow) -> LayerEffectShadow {
    LayerEffectShadow {
        present: Some(true),
        show_in_dialog: Some(true),
        enabled: Some(shadow.enabled.unwrap_or(true)),
        size: shadow.size.map(ag_units),
        angle: shadow.angle.or(Some(120.0)),
        distance: shadow.distance.map(ag_units),
        color: shadow.color.as_ref().map(ag_colour),
        blend_mode: Some(BlendMode::Multiply),
        opacity: Some(shadow.opacity.unwrap_or(0.75).clamp(0.0, 1.0)),
        use_global_light: Some(false),
        antialiased: Some(true),
        ..Default::default()
    }
}

fn ag_glow(glow: &EffectGlow) -> LayerEffectsOuterGlow {
    LayerEffectsOuterGlow {
        present: Some(true),
        show_in_dialog: Some(true),
        enabled: Some(glow.enabled.unwrap_or(true)),
        size: glow.size.map(ag_units),
        color: glow.color.as_ref().map(ag_colour),
        blend_mode: Some(BlendMode::Screen),
        opacity: Some(glow.opacity.unwrap_or(0.75).clamp(0.0, 1.0)),
        source: Some(GlowSource::Edge),
        antialiased: Some(true),
        choke: glow.choke.map(ag_units),
        ..Default::default()
    }
}

fn ag_gradient(gradient: &EffectGradient) -> AgEffectGradient {
    let stops = gradient
        .color_stops
        .iter()
        .map(|stop| ColorStop {
            color: stop
                .color
                .as_ref()
                .map(ag_colour)
                .unwrap_or(Color::Rgb(Rgb {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                })),
            location: stop.location.unwrap_or(0.0).clamp(0.0, 1.0),
            midpoint: 0.5,
        })
        .collect();
    AgEffectGradient::Solid(EffectSolidGradient {
        name: "Guazzo".into(),
        smoothness: Some(1.0),
        color_stops: stops,
        opacity_stops: Vec::new(),
    })
}

fn effects_to_psd(fx: &LayerEffects) -> LayerEffectsInfo {
    let mut info = LayerEffectsInfo {
        disabled: Some(fx.disabled),
        scale: Some(1.0),
        drop_shadow: (!fx.drop_shadow.is_empty())
            .then(|| fx.drop_shadow.iter().map(ag_shadow).collect()),
        inner_shadow: (!fx.inner_shadow.is_empty())
            .then(|| fx.inner_shadow.iter().map(ag_shadow).collect()),
        outer_glow: fx.outer_glow.as_ref().map(ag_glow),
        inner_glow: fx.inner_glow.as_ref().map(|glow| LayerEffectInnerGlow {
            present: Some(true),
            show_in_dialog: Some(true),
            enabled: Some(glow.enabled.unwrap_or(true)),
            size: glow.size.map(ag_units),
            color: glow.color.as_ref().map(ag_colour),
            blend_mode: Some(BlendMode::Screen),
            opacity: Some(glow.opacity.unwrap_or(0.75).clamp(0.0, 1.0)),
            source: Some(GlowSource::Edge),
            technique: Some(GlowTechnique::Softer),
            antialiased: Some(true),
            choke: glow.choke.map(ag_units),
            ..Default::default()
        }),
        bevel: fx.bevel.as_ref().map(|bevel| LayerEffectBevel {
            present: Some(true),
            show_in_dialog: Some(true),
            enabled: Some(bevel.enabled.unwrap_or(true)),
            size: bevel.size.map(ag_units),
            angle: bevel.angle.or(Some(120.0)),
            strength: Some(1.0),
            highlight_color: bevel.highlight_color.as_ref().map(ag_colour),
            shadow_color: bevel.shadow_color.as_ref().map(ag_colour),
            style: Some(BevelStyle::InnerBevel),
            highlight_opacity: Some(bevel.highlight_opacity.unwrap_or(0.75).clamp(0.0, 1.0)),
            shadow_opacity: Some(bevel.shadow_opacity.unwrap_or(0.75).clamp(0.0, 1.0)),
            direction: Some(match bevel.direction.as_deref() {
                Some("down") => BevelDirection::Down,
                _ => BevelDirection::Up,
            }),
            use_global_light: Some(false),
            ..Default::default()
        }),
        solid_fill: (!fx.solid_fill.is_empty()).then(|| {
            fx.solid_fill
                .iter()
                .map(|fill| LayerEffectSolidFill {
                    present: Some(true),
                    show_in_dialog: Some(true),
                    enabled: Some(fill.enabled.unwrap_or(true)),
                    blend_mode: Some(BlendMode::Normal),
                    color: fill.color.as_ref().map(ag_colour),
                    opacity: Some(fill.opacity.unwrap_or(1.0).clamp(0.0, 1.0)),
                })
                .collect()
        }),
        stroke: (!fx.stroke.is_empty()).then(|| {
            fx.stroke
                .iter()
                .map(|stroke| LayerEffectStroke {
                    present: Some(true),
                    show_in_dialog: Some(true),
                    enabled: Some(stroke.enabled.unwrap_or(true)),
                    size: stroke.size.map(ag_units),
                    position: Some(StrokePosition::Outside),
                    fill_type: Some(StrokeFillType::Color),
                    blend_mode: Some(BlendMode::Normal),
                    opacity: Some(stroke.opacity.unwrap_or(1.0).clamp(0.0, 1.0)),
                    color: stroke.color.as_ref().map(ag_colour),
                    ..Default::default()
                })
                .collect()
        }),
        gradient_overlay: (!fx.gradient_overlay.is_empty()).then(|| {
            fx.gradient_overlay
                .iter()
                .map(|overlay| LayerEffectGradientOverlay {
                    blend_mode: Some("normal".into()),
                    present: Some(true),
                    show_in_dialog: Some(true),
                    enabled: Some(overlay.enabled.unwrap_or(true)),
                    opacity: Some(overlay.opacity.unwrap_or(1.0).clamp(0.0, 1.0)),
                    align: Some(true),
                    scale: Some(1.0),
                    reverse: Some(overlay.reverse),
                    gradient_type: Some(match overlay.kind.as_deref() {
                        Some("radial") => GradientStyle::Radial,
                        _ => GradientStyle::Linear,
                    }),
                    angle: overlay.angle.or(Some(90.0)),
                    gradient: Some(ag_gradient(overlay)),
                    ..Default::default()
                })
                .collect()
        }),
        ..Default::default()
    };
    if info.drop_shadow.is_none() {
        info.drop_shadow = None;
    }
    info
}

fn effect_colour(colour: &Color) -> Option<EffectColour> {
    match colour {
        Color::Rgb(rgb) => Some(EffectColour {
            r: rgb.r,
            g: rgb.g,
            b: rgb.b,
        }),
        _ => None,
    }
}

fn effect_angle(value: Option<f64>) -> Option<f64> {
    value.filter(|v| v.is_finite())
}

fn effects_from_psd(info: &LayerEffectsInfo) -> Option<LayerEffects> {
    let shadows = |list: &Option<Vec<LayerEffectShadow>>| {
        list.as_ref()
            .map(|items| {
                items
                    .iter()
                    .map(|shadow| EffectShadow {
                        enabled: shadow.enabled.or(shadow.present),
                        color: shadow.color.as_ref().and_then(effect_colour),
                        opacity: shadow.opacity,
                        angle: shadow.angle,
                        distance: shadow.distance.map(|u| u.value),
                        size: shadow.size.map(|u| u.value),
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let glow = |source: Option<&LayerEffectsOuterGlow>, inner: Option<&LayerEffectInnerGlow>| {
        if let Some(glow) = source {
            Some(EffectGlow {
                enabled: glow.enabled.or(glow.present),
                color: glow.color.as_ref().and_then(effect_colour),
                opacity: glow.opacity,
                size: glow.size.map(|u| u.value),
                choke: glow.choke.map(|u| u.value),
            })
        } else {
            inner.map(|glow| EffectGlow {
                enabled: glow.enabled.or(glow.present),
                color: glow.color.as_ref().and_then(effect_colour),
                opacity: glow.opacity,
                size: glow.size.map(|u| u.value),
                choke: glow.choke.map(|u| u.value),
            })
        }
    };
    let fx = LayerEffects {
        disabled: info.disabled.unwrap_or(false),
        drop_shadow: shadows(&info.drop_shadow),
        inner_shadow: shadows(&info.inner_shadow),
        outer_glow: glow(info.outer_glow.as_ref(), None),
        inner_glow: glow(None, info.inner_glow.as_ref()),
        bevel: info.bevel.as_ref().map(|bevel| EffectBevel {
            enabled: bevel.enabled.or(bevel.present),
            size: bevel.size.map(|u| u.value),
            angle: effect_angle(bevel.angle),
            direction: Some(match bevel.direction {
                Some(BevelDirection::Down) => "down".into(),
                _ => "up".into(),
            }),
            highlight_color: bevel.highlight_color.as_ref().and_then(effect_colour),
            highlight_opacity: bevel.highlight_opacity,
            shadow_color: bevel.shadow_color.as_ref().and_then(effect_colour),
            shadow_opacity: bevel.shadow_opacity,
        }),
        solid_fill: info
            .solid_fill
            .as_ref()
            .map(|items| {
                items
                    .iter()
                    .map(|fill| EffectFill {
                        enabled: fill.enabled.or(fill.present),
                        color: fill.color.as_ref().and_then(effect_colour),
                        opacity: fill.opacity,
                    })
                    .collect()
            })
            .unwrap_or_default(),
        stroke: info
            .stroke
            .as_ref()
            .map(|items| {
                items
                    .iter()
                    .map(|stroke| EffectStroke {
                        enabled: stroke.enabled.or(stroke.present),
                        color: stroke.color.as_ref().and_then(effect_colour),
                        opacity: stroke.opacity,
                        size: stroke.size.map(|u| u.value),
                        fill_type: None,
                    })
                    .collect()
            })
            .unwrap_or_default(),
        gradient_overlay: info
            .gradient_overlay
            .as_ref()
            .map(|items| {
                items
                    .iter()
                    .map(|overlay| {
                        let stops = match overlay.gradient.as_ref() {
                            Some(AgEffectGradient::Solid(solid)) => solid
                                .color_stops
                                .iter()
                                .map(|stop| EffectGradientStop {
                                    color: effect_colour(&stop.color),
                                    location: Some(stop.location),
                                })
                                .collect(),
                            _ => Vec::new(),
                        };
                        EffectGradient {
                            enabled: overlay.enabled.or(overlay.present),
                            opacity: overlay.opacity,
                            angle: overlay.angle,
                            reverse: overlay.reverse.unwrap_or(false),
                            kind: Some(match overlay.gradient_type {
                                Some(GradientStyle::Radial) => "radial".into(),
                                _ => "linear".into(),
                            }),
                            color_stops: stops,
                            gradient_type: Some("solid".into()),
                        }
                    })
                    .collect()
            })
            .unwrap_or_default(),
    };
    if fx.is_empty() {
        None
    } else {
        Some(fx)
    }
}

fn text_recipe_to_psd(
    meta: &serde_json::Value,
    fallback_x: f64,
    fallback_y: f64,
) -> Option<LayerTextData> {
    let lines = meta.get("lines")?.as_array()?;
    let size = meta.get("size").and_then(|v| v.as_f64()).unwrap_or(48.0);
    let x = meta.get("x").and_then(|v| v.as_f64()).unwrap_or(fallback_x);
    let y = meta.get("y").and_then(|v| v.as_f64()).unwrap_or(fallback_y);
    let w = meta.get("w").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let h = meta.get("h").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let align = match meta.get("align").and_then(|v| v.as_str()).unwrap_or("left") {
        "center" => Justification::Center,
        "right" => Justification::Right,
        _ => Justification::Left,
    };

    let mut text = String::new();
    let mut runs = Vec::new();
    let mut first_style: Option<TextStyle> = None;
    for (line_index, line) in lines.iter().enumerate() {
        if line_index > 0 {
            text.push('\n');
            let style = runs
                .last()
                .map(|r: &TextStyleRun| r.style.clone())
                .unwrap_or_default();
            runs.push(TextStyleRun {
                length: 1.0,
                style: style.clone(),
            });
            first_style.get_or_insert(style);
        }
        if let Some(segs) = line.as_array() {
            for seg in segs {
                let piece = seg.get("text").and_then(|v| v.as_str()).unwrap_or("");
                let len = piece.encode_utf16().count();
                if len == 0 {
                    continue;
                }
                let style = text_run_style(meta, seg, size);
                if first_style.is_none() {
                    first_style = Some(style.clone());
                }
                text.push_str(piece);
                runs.push(TextStyleRun {
                    length: len as f64,
                    style,
                });
            }
        }
    }
    if text.is_empty() {
        return None;
    }
    let base = first_style.unwrap_or_else(|| TextStyle {
        font_size: Some(size.max(1.0)),
        ..Default::default()
    });
    Some(LayerTextData {
        text,
        transform: Some(vec![1.0, 0.0, 0.0, 1.0, x, y]),
        anti_alias: Some(AntiAlias::Smooth),
        gridding: Some(TextGridding::None),
        orientation: Some(Orientation::Horizontal),
        left: Some(x),
        top: Some(y),
        right: Some(x + w),
        bottom: Some(y + h),
        shape_type: Some(if meta.get("wrap").and_then(|v| v.as_f64()).is_some() {
            TextShapeType::Box
        } else {
            TextShapeType::Point
        }),
        style: Some(base),
        style_runs: Some(runs),
        paragraph_style: Some(ParagraphStyle {
            justification: Some(align),
            ..Default::default()
        }),
        ..Default::default()
    })
}

fn blend_name(mode: BlendMode) -> String {
    match mode {
        BlendMode::PassThrough => "pass through",
        BlendMode::Normal => "normal",
        BlendMode::Dissolve => "dissolve",
        BlendMode::Darken => "darken",
        BlendMode::Multiply => "multiply",
        BlendMode::ColorBurn => "color-burn",
        BlendMode::LinearBurn => "linear-burn",
        BlendMode::DarkerColor => "darker-color",
        BlendMode::Lighten => "lighten",
        BlendMode::Screen => "screen",
        BlendMode::ColorDodge => "color-dodge",
        BlendMode::LinearDodge => "linear-dodge",
        BlendMode::LighterColor => "lighter-color",
        BlendMode::Overlay => "overlay",
        BlendMode::SoftLight => "soft-light",
        BlendMode::HardLight => "hard-light",
        BlendMode::VividLight => "vivid-light",
        BlendMode::LinearLight => "linear-light",
        BlendMode::PinLight => "pin-light",
        BlendMode::HardMix => "hard-mix",
        BlendMode::Difference => "difference",
        BlendMode::Exclusion => "exclusion",
        BlendMode::Subtract => "subtract",
        BlendMode::Divide => "divide",
        BlendMode::Hue => "hue",
        BlendMode::Saturation => "saturation",
        BlendMode::Color => "color",
        BlendMode::Luminosity => "luminosity",
        _ => "normal",
    }
    .to_string()
}

fn parse_blend(mode: &str) -> BlendMode {
    match mode.trim().to_ascii_lowercase().as_str() {
        "normal" => BlendMode::Normal,
        "dissolve" => BlendMode::Dissolve,
        "darken" => BlendMode::Darken,
        "multiply" => BlendMode::Multiply,
        "color-burn" | "color burn" => BlendMode::ColorBurn,
        "linear-burn" | "linear burn" => BlendMode::LinearBurn,
        "darker-color" | "darker color" => BlendMode::DarkerColor,
        "lighten" => BlendMode::Lighten,
        "screen" => BlendMode::Screen,
        "color-dodge" | "color dodge" => BlendMode::ColorDodge,
        "linear-dodge" | "linear dodge" => BlendMode::LinearDodge,
        "lighter-color" | "lighter color" => BlendMode::LighterColor,
        "overlay" => BlendMode::Overlay,
        "soft-light" | "soft light" => BlendMode::SoftLight,
        "hard-light" | "hard light" => BlendMode::HardLight,
        "vivid-light" | "vivid light" => BlendMode::VividLight,
        "linear-light" | "linear light" => BlendMode::LinearLight,
        "pin-light" | "pin light" => BlendMode::PinLight,
        "hard-mix" | "hard mix" => BlendMode::HardMix,
        "difference" => BlendMode::Difference,
        "exclusion" => BlendMode::Exclusion,
        "subtract" => BlendMode::Subtract,
        "divide" => BlendMode::Divide,
        "hue" => BlendMode::Hue,
        "saturation" => BlendMode::Saturation,
        "color" => BlendMode::Color,
        "luminosity" => BlendMode::Luminosity,
        _ => BlendMode::Normal,
    }
}

fn clamp_dim(v: i64) -> i64 {
    v.clamp(1, MAX_DIM as i64)
}

#[allow(dead_code)]
fn group_marker() -> SectionDivider {
    SectionDivider {
        divider_type: SectionDividerType::OpenFolder,
        key: None,
        sub_type: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ag_psd::psd::{LinkedFile, PlacedLayer, PlacedLayerType};
    use guazzo_core::document::Document;

    #[test]
    fn rejects_non_psd_and_oversize_headers() {
        assert!(check_psd_header(b"hello").unwrap().is_none());
        let mut h = vec![0u8; 26];
        h[0..4].copy_from_slice(b"8BPS");
        h[14..18].copy_from_slice(&20_000u32.to_be_bytes());
        h[18..22].copy_from_slice(&10u32.to_be_bytes());
        assert!(check_psd_header(&h).unwrap_err().contains("canvas limit"));
    }

    #[test]
    fn exports_live_text_with_runs() {
        let mut doc = Document::new(64, 32).unwrap();
        let id = doc.add_layer("Headline");
        if let Some(layer) = doc.find_mut(id) {
            layer.text_data = Some(serde_json::json!({
                "lines": [
                    [{"text":"Hello","bold":true,"italic":false,"underline":false,"strike":false,"font":"Arial"}],
                    [{"text":"World","bold":false,"italic":false,"underline":false,"strike":false,"font":"Arial"}]
                ],
                "x": 4.0, "y": 6.0, "w": 40.0, "h": 18.0,
                "size": 14.0, "color": [20, 40, 200], "align": "left"
            }));
        }
        let bytes = document_to_psd(&doc).unwrap();
        let psd = ag_psd::read_psd(&bytes, &ReadOptions::default()).unwrap();
        let layer = psd.children.as_ref().unwrap().first().unwrap();
        let text = layer.additional_info.text.as_ref().expect("text record");
        assert_eq!(text.text, "Hello\nWorld");
        assert_eq!(
            text.style.as_ref().unwrap().font.as_ref().unwrap().name,
            "Arial"
        );
        assert_eq!(text.style.as_ref().unwrap().font_size, Some(14.0));
        let runs = text.style_runs.as_ref().unwrap();
        assert_eq!(runs.iter().map(|r| r.length as usize).sum::<usize>(), 11);

        let imported = psd_to_document(&bytes).unwrap();
        let id = imported
            .doc
            .all_layers()
            .into_iter()
            .find(|id| imported.doc.find(*id).is_some_and(|l| l.name == "Headline"))
            .expect("imported text layer");
        let layer = imported.doc.find(id).unwrap();
        let meta = layer.text_data.as_ref().expect("text recipe");
        assert_eq!(meta["size"], 14.0);
        let colour = meta["color"].as_array().unwrap();
        for (got, want) in colour.iter().zip([20.0, 40.0, 200.0]) {
            assert!((got.as_f64().unwrap() - want).abs() <= 1.0);
        }
        let first = &meta["lines"][0][0];
        assert_eq!(first["text"], "Hello");
        assert_eq!(first["bold"], true);
    }
    #[test]
    fn text_surrogate_pair_run_lengths_round_trip() {
        let mut doc = Document::new(64, 32).unwrap();
        let id = doc.add_layer("Emoji");
        if let Some(layer) = doc.find_mut(id) {
            layer.text_data = Some(serde_json::json!({
                "lines": [[
                    {"text":"A","bold":false,"italic":false,"underline":false,"strike":false,"font":"Arial"},
                    {"text":"😀B","bold":true,"italic":false,"underline":false,"strike":false,"font":"Arial"}
                ]],
                "x": 0.0, "y": 0.0, "w": 32.0, "h": 16.0,
                "size": 14.0, "color": [0, 0, 0], "align": "left"
            }));
        }
        let bytes = document_to_psd(&doc).unwrap();
        let psd = ag_psd::read_psd(&bytes, &ReadOptions::default()).unwrap();
        let layer = psd.children.as_ref().unwrap().first().unwrap();
        let text = layer.additional_info.text.as_ref().expect("text record");
        assert_eq!(text.text, "A😀B");
        let runs = text.style_runs.as_ref().unwrap();
        // A (1) + emoji surrogate pair (2) + B (1) = 4 UTF-16 units.
        assert_eq!(runs.iter().map(|r| r.length as usize).sum::<usize>(), 4);

        let imported = psd_to_document(&bytes).unwrap();
        let found = imported
            .doc
            .all_layers()
            .into_iter()
            .find(|id| imported.doc.find(*id).is_some_and(|l| l.name == "Emoji"))
            .expect("imported emoji text layer");
        let meta = imported
            .doc
            .find(found)
            .unwrap()
            .text_data
            .as_ref()
            .unwrap();
        let line = meta["lines"][0].as_array().unwrap();
        let joined: String = line
            .iter()
            .map(|s| s["text"].as_str().unwrap_or(""))
            .collect();
        assert_eq!(joined, "A😀B");
        assert!(line.iter().any(|s| s["bold"].as_bool() == Some(true)
            && s["text"].as_str().is_some_and(|t| t.contains('😀'))));
    }

    #[test]
    fn exports_and_imports_per_run_size_and_colour() {
        let mut doc = Document::new(64, 32).unwrap();
        let id = doc.add_layer("Runs");
        if let Some(layer) = doc.find_mut(id) {
            layer.text_data = Some(serde_json::json!({
                "lines": [[
                    {"text":"Red","bold":true,"italic":false,"underline":false,
                     "strike":false,"font":"Arial","size":20.0,"color":[200,10,10]},
                    {"text":"Green","bold":false,"italic":true,"underline":false,
                     "strike":false,"font":"Georgia","size":12.0,"color":[10,180,10]},
                    {"text":"Blue","bold":false,"italic":false,"underline":true,
                     "strike":true,"font":"Courier New","size":14.0,"color":[10,10,200]}
                ]],
                "x": 4.0, "y": 6.0, "w": 60.0, "h": 24.0,
                "size": 14.0, "color": [0, 0, 0], "align": "left"
            }));
        }
        let bytes = document_to_psd(&doc).unwrap();
        let imported = psd_to_document(&bytes).unwrap();
        let id = imported
            .doc
            .all_layers()
            .into_iter()
            .find(|id| imported.doc.find(*id).is_some_and(|l| l.name == "Runs"))
            .expect("imported text layer");
        let segs = imported.doc.find(id).unwrap().text_data.as_ref().unwrap()["lines"][0]
            .as_array()
            .unwrap();
        assert_eq!(segs.len(), 3, "segments: {segs:?}");
        assert_eq!(segs[0]["text"], "Red");
        assert_eq!(segs[0]["bold"], true);
        assert_eq!(segs[0]["size"], 20.0);
        assert_eq!(segs[0]["color"], serde_json::json!([200, 10, 10]));
        assert_eq!(segs[1]["text"], "Green");
        assert_eq!(segs[1]["italic"], true);
        assert_eq!(segs[1]["font"], "Georgia");
        assert_eq!(segs[1]["size"], 12.0);
        assert_eq!(segs[1]["color"], serde_json::json!([10, 180, 10]));
        assert_eq!(segs[2]["text"], "Blue");
        assert_eq!(segs[2]["underline"], true);
        assert_eq!(segs[2]["strike"], true);
        assert_eq!(segs[2]["size"], 14.0);
        assert_eq!(segs[2]["color"], serde_json::json!([10, 10, 200]));
    }

    #[test]
    fn exports_and_imports_layer_effects() {
        let mut doc = Document::new(32, 24).unwrap();
        let id = doc.add_layer("Styled");
        if let Some(layer) = doc.find_mut(id) {
            layer.effects = Some(LayerEffects {
                drop_shadow: vec![EffectShadow {
                    enabled: Some(true),
                    color: Some(EffectColour {
                        r: 10.0,
                        g: 20.0,
                        b: 30.0,
                    }),
                    opacity: Some(0.6),
                    angle: Some(120.0),
                    distance: Some(4.0),
                    size: Some(6.0),
                }],
                inner_shadow: vec![EffectShadow {
                    enabled: Some(true),
                    color: Some(EffectColour {
                        r: 1.0,
                        g: 2.0,
                        b: 3.0,
                    }),
                    opacity: Some(0.5),
                    angle: Some(45.0),
                    distance: Some(2.0),
                    size: Some(3.0),
                }],
                outer_glow: Some(EffectGlow {
                    enabled: Some(true),
                    color: Some(EffectColour {
                        r: 255.0,
                        g: 200.0,
                        b: 0.0,
                    }),
                    opacity: Some(0.8),
                    size: Some(9.0),
                    choke: Some(2.0),
                }),
                inner_glow: Some(EffectGlow {
                    enabled: Some(true),
                    color: Some(EffectColour {
                        r: 255.0,
                        g: 255.0,
                        b: 0.0,
                    }),
                    opacity: Some(0.7),
                    size: Some(4.0),
                    choke: Some(1.0),
                }),
                solid_fill: vec![EffectFill {
                    enabled: Some(true),
                    color: Some(EffectColour {
                        r: 12.0,
                        g: 34.0,
                        b: 56.0,
                    }),
                    opacity: Some(0.9),
                }],
                gradient_overlay: vec![EffectGradient {
                    enabled: Some(true),
                    opacity: Some(0.8),
                    angle: Some(90.0),
                    reverse: false,
                    kind: Some("linear".into()),
                    color_stops: vec![
                        EffectGradientStop {
                            color: Some(EffectColour {
                                r: 255.0,
                                g: 0.0,
                                b: 0.0,
                            }),
                            location: Some(0.0),
                        },
                        EffectGradientStop {
                            color: Some(EffectColour {
                                r: 0.0,
                                g: 0.0,
                                b: 255.0,
                            }),
                            location: Some(1.0),
                        },
                    ],
                    gradient_type: Some("solid".into()),
                }],
                stroke: vec![EffectStroke {
                    enabled: Some(true),
                    color: Some(EffectColour {
                        r: 0.0,
                        g: 0.0,
                        b: 0.0,
                    }),
                    opacity: Some(1.0),
                    size: Some(3.0),
                    fill_type: None,
                }],
                bevel: Some(EffectBevel {
                    enabled: Some(true),
                    size: Some(5.0),
                    angle: Some(120.0),
                    direction: Some("down".into()),
                    highlight_color: Some(EffectColour {
                        r: 255.0,
                        g: 255.0,
                        b: 255.0,
                    }),
                    highlight_opacity: Some(0.75),
                    shadow_color: Some(EffectColour {
                        r: 0.0,
                        g: 0.0,
                        b: 0.0,
                    }),
                    shadow_opacity: Some(0.75),
                }),
                ..Default::default()
            });
        }
        let bytes = document_to_psd(&doc).unwrap();
        let psd = ag_psd::read_psd(&bytes, &ReadOptions::default()).unwrap();
        let info = psd.children.as_ref().unwrap().first().unwrap();
        let fx = info
            .additional_info
            .effects
            .as_ref()
            .expect("effects record");
        assert_eq!(fx.drop_shadow.as_ref().map(Vec::len), Some(1));
        assert_eq!(fx.inner_shadow.as_ref().map(Vec::len), Some(1));
        assert_eq!(fx.outer_glow.as_ref().unwrap().size.unwrap().value, 9.0);
        assert_eq!(fx.inner_glow.as_ref().unwrap().size.unwrap().value, 4.0);
        assert_eq!(fx.solid_fill.as_ref().map(Vec::len), Some(1));
        assert_eq!(fx.gradient_overlay.as_ref().map(Vec::len), Some(1));
        assert_eq!(fx.stroke.as_ref().map(Vec::len), Some(1));
        assert_eq!(
            fx.bevel.as_ref().unwrap().direction,
            Some(BevelDirection::Down)
        );
        let imported = psd_to_document(&bytes).unwrap();
        let imported_id = imported
            .doc
            .all_layers()
            .into_iter()
            .find(|id| imported.doc.find(*id).is_some_and(|l| l.name == "Styled"))
            .expect("imported styled layer");
        let layer = imported.doc.find(imported_id).unwrap();
        let fx = layer.effects.as_ref().expect("imported effects");
        assert_eq!(fx.drop_shadow.len(), 1);
        assert_eq!(fx.inner_shadow.len(), 1);
        assert_eq!(fx.outer_glow.as_ref().unwrap().size, Some(9.0));
        assert_eq!(fx.inner_glow.as_ref().unwrap().size, Some(4.0));
        assert_eq!(fx.solid_fill.len(), 1);
        assert_eq!(fx.gradient_overlay.len(), 1);
        assert_eq!(fx.stroke.len(), 1);
        assert_eq!(
            fx.bevel.as_ref().unwrap().direction.as_deref(),
            Some("down")
        );
    }

    #[test]
    fn exports_and_imports_all_adjustment_layers() {
        let specs = vec![
            serde_json::json!({"kind":"brightness-contrast","brightness":12,"contrast":8}),
            serde_json::json!({"kind":"levels","levels":{"inBlack":10,"inWhite":240,"gamma":1.2,"outBlack":4,"outWhite":250},"levelsChannels":{"r":{"inBlack":0,"inWhite":255,"gamma":1.0,"outBlack":0,"outWhite":128}}}),
            serde_json::json!({"kind":"curves","curves":{"rgb":[{"x":0,"y":0},{"x":128,"y":140},{"x":255,"y":255}],"r":[{"x":0,"y":10},{"x":255,"y":250}]}}),
            serde_json::json!({"kind":"exposure","stops":0.5,"exposureOffset":0.02,"exposureGamma":1.1}),
            serde_json::json!({"kind":"vibrance","amount":30,"vibranceSaturation":10}),
            serde_json::json!({"kind":"hue-sat","hue":20,"saturation":10,"lightness":-5}),
            serde_json::json!({"kind":"color-balance","colorBalance":{"shadows":{"r":5,"g":-3,"b":2},"midtones":{"r":-2,"g":4,"b":-1},"highlights":{"r":1,"g":2,"b":3},"preserveLuminosity":true}}),
            serde_json::json!({"kind":"black-white","blackWhite":{"r":50,"y":30,"g":70,"c":40,"b":60,"m":20},"blackWhiteTint":[220,180,120]}),
            serde_json::json!({"kind":"photo-filter","photoFilter":{"color":[200,100,50],"density":40,"preserveLuminosity":false}}),
            serde_json::json!({"kind":"invert"}),
            serde_json::json!({"kind":"posterize","posterizeLevels":6}),
            serde_json::json!({"kind":"threshold","thresholdLevel":100}),
            serde_json::json!({"kind":"gradient-map","map":[{"pos":0,"color":[0,0,0]},{"pos":0.4,"color":[255,20,20]},{"pos":1,"color":[255,255,255]}]}),
            serde_json::json!({"kind":"channel-mixer","mixer":{"red":{"r":90,"g":10,"b":5,"constant":2},"green":{"r":5,"g":80,"b":15,"constant":-1},"blue":{"r":0,"g":10,"b":90,"constant":3}}}),
            serde_json::json!({"kind":"selective-colour","selective":{"mode":"absolute","ranges":[{"c":10,"m":-5,"y":0,"k":2},{"c":0,"m":0,"y":0,"k":0},{"c":0,"m":0,"y":0,"k":0},{"c":0,"m":0,"y":0,"k":0},{"c":0,"m":0,"y":0,"k":0},{"c":0,"m":0,"y":0,"k":0},{"c":0,"m":0,"y":0,"k":0},{"c":0,"m":0,"y":0,"k":0},{"c":-2,"m":1,"y":0,"k":0}]}}),
            serde_json::json!({"kind":"color-lookup","lookup":{"name":"Invert","size":2,"domainMin":[0.0,0.0,0.0],"domainMax":[1.0,1.0,1.0],"data":[1,1,1, 0,1,1, 1,0,1, 0,0,1, 1,1,0, 0,1,0, 1,0,0, 0,0,0]}}),
        ];
        for spec in specs {
            let kind = spec["kind"].as_str().unwrap().to_string();
            let mut doc = Document::new(16, 16).unwrap();
            doc.add_adjust_layer(spec.clone());
            let bytes = document_to_psd(&doc).unwrap();
            let psd = ag_psd::read_psd(&bytes, &ReadOptions::default()).unwrap();
            let child = psd.children.as_ref().unwrap().first().unwrap();
            assert!(
                child.additional_info.adjustment.is_some(),
                "{kind}: adjustment record missing"
            );
            let imported = psd_to_document(&bytes).unwrap();
            let layer = imported
                .doc
                .all_layers()
                .into_iter()
                .find_map(|id| imported.doc.find(id))
                .expect("imported adjustment layer");
            assert_eq!(layer.kind, LayerKind::Adjust, "{kind}: wrong layer kind");
            let imported_spec = layer.adjust.clone().expect("imported adjustment spec");
            assert_eq!(imported_spec["kind"], kind);
            let before = guazzo_core::adjust::compile_adjust(&spec);
            let after = guazzo_core::adjust::compile_adjust(&imported_spec);
            for rgb in [
                [10.0, 20.0, 30.0],
                [128.0, 64.0, 200.0],
                [255.0, 0.0, 0.0],
                [0.0, 0.0, 0.0],
                [200.0, 200.0, 200.0],
            ] {
                let a = before.apply(rgb[0], rgb[1], rgb[2]);
                let b = after.apply(rgb[0], rgb[1], rgb[2]);
                for c in 0..3 {
                    assert!(
                        a[c].abs_diff(b[c]) <= 1,
                        "{kind}: pixels differ at {rgb:?}: {a:?} vs {b:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn hue_saturation_bands_round_trip() {
        let spec = serde_json::json!({
            "kind": "hue-sat",
            "hue": 10,
            "saturation": 5,
            "lightness": -2,
            "hueRanges": {
                "reds": {"a": -30, "b": -10, "c": 10, "d": 30, "hue": 15, "saturation": 20, "lightness": -5},
                "blues": {"a": 180, "b": 200, "c": 220, "d": 240, "hue": -20, "saturation": -10, "lightness": 3},
            },
        });
        let mut doc = Document::new(8, 8).unwrap();
        doc.add_adjust_layer(spec.clone());
        let bytes = document_to_psd(&doc).unwrap();
        let psd = ag_psd::read_psd(&bytes, &ReadOptions::default()).unwrap();
        let child = psd.children.as_ref().unwrap().first().unwrap();
        let Some(AdjustmentLayer::HueSaturation(hs)) = child.additional_info.adjustment.as_ref()
        else {
            panic!("hue/saturation record missing");
        };
        let reds = hs.reds.as_ref().expect("reds band");
        assert_eq!((reds.a, reds.b, reds.c, reds.d), (-30.0, -10.0, 10.0, 30.0));
        assert_eq!(
            (reds.hue, reds.saturation, reds.lightness),
            (15.0, 20.0, -5.0)
        );
        assert!(hs.blues.is_some());
        assert_eq!(hs.greens.as_ref().unwrap().hue, 0.0);

        let imported = psd_to_document(&bytes).unwrap();
        let layer = imported
            .doc
            .all_layers()
            .into_iter()
            .find_map(|id| imported.doc.find(id))
            .expect("imported adjustment layer");
        let ranges = layer.adjust.as_ref().unwrap()["hueRanges"]
            .as_object()
            .expect("hueRanges");
        assert_eq!(ranges["reds"]["hue"], 15.0);
        assert_eq!(ranges["reds"]["a"], -30.0);
        assert_eq!(ranges["blues"]["lightness"], 3.0);
    }

    #[test]
    fn pixel_layer_mask_exports_with_psd_polarity() {
        let mut doc = Document::new(4, 2).unwrap();
        let id = doc.add_layer("Red");
        let layer = doc.find_mut(id).unwrap();
        layer.grid.fill_rect(0, 0, 4, 2, [200, 30, 40, 255]);
        let mask = doc.attach_mask(id).expect("layer mask");
        let mut m = vec![0u8; 4 * 2 * 4];
        for y in 0..2 {
            for x in 0..4 {
                let stored = if x < 2 { 255 } else { 0 };
                let i = ((y * 4 + x) * 4) as usize;
                m[i..i + 4].copy_from_slice(&[stored, stored, stored, 255]);
            }
        }
        mask.write_rect(0, 0, 4, 2, &m).unwrap();

        let bytes = document_to_psd(&doc).unwrap();
        let psd = ag_psd::read_psd(&bytes, &ReadOptions::default()).unwrap();
        let child = &psd.children.as_ref().unwrap()[0];
        let psd_mask = child
            .additional_info
            .mask
            .as_ref()
            .and_then(|m| m.image_data.as_ref().or(m.canvas.as_ref()))
            .expect("PSD mask record");
        assert_eq!(psd_mask.data[0], 0);
        assert_eq!(psd_mask.data[12], 255);

        let imported = psd_to_document(&bytes).unwrap();
        let rgba = imported.doc.composite().unwrap();
        assert_eq!(&rgba[0..4], &[0, 0, 0, 0], "mask hides the left");
        assert_eq!(&rgba[12..16], &[200, 30, 40, 255], "right stays red");
    }

    #[test]
    fn adjustment_layer_mask_round_trips_with_psd_polarity() {
        let mut doc = Document::new(4, 2).unwrap();
        doc.add_background("Background");
        let id = doc.add_adjust_layer(serde_json::json!({"kind": "invert"}));
        let grid = doc.attach_mask(id).expect("layer mask");
        let mut mask = vec![0u8; 4 * 2 * 4];
        for y in 0..2 {
            for x in 0..4 {
                // Guazzo stores inverse coverage: left half is hidden (255),
                // right half is visible (0).
                let stored = if x < 2 { 255 } else { 0 };
                let i = ((y * 4 + x) * 4) as usize;
                mask[i..i + 4].copy_from_slice(&[stored, stored, stored, 255]);
            }
        }
        grid.write_rect(0, 0, 4, 2, &mask).unwrap();

        let bytes = document_to_psd(&doc).unwrap();
        let psd = ag_psd::read_psd(&bytes, &ReadOptions::default()).unwrap();
        let child = psd
            .children
            .as_ref()
            .unwrap()
            .iter()
            .find(|c| c.additional_info.adjustment.is_some())
            .expect("adjustment layer");
        let psd_mask = child
            .additional_info
            .mask
            .as_ref()
            .and_then(|m| m.image_data.as_ref().or(m.canvas.as_ref()))
            .expect("PSD mask record");
        assert_eq!(psd_mask.data[0], 0, "hidden Guazzo pixel is black in PSD");
        assert_eq!(
            psd_mask.data[12], 255,
            "visible Guazzo pixel is white in PSD"
        );

        let imported = psd_to_document(&bytes).unwrap();
        let layer = imported
            .doc
            .all_layers()
            .into_iter()
            .filter_map(|id| imported.doc.find(id))
            .find(|l| l.kind == LayerKind::Adjust)
            .expect("imported adjustment layer");
        assert_eq!(
            guazzo_core::document::mask_at(layer.mask.as_ref(), 0, 0, 255),
            0
        );
        assert_eq!(
            guazzo_core::document::mask_at(layer.mask.as_ref(), 3, 0, 255),
            255
        );
        let rgba = imported.doc.composite().unwrap();
        assert_eq!(&rgba[0..4], &[255, 255, 255, 255], "mask hides the left");
        assert_eq!(&rgba[12..16], &[0, 0, 0, 255], "invert shows on the right");
    }

    #[test]
    #[cfg(feature = "vendored-psd")]
    fn exports_and_imports_solid_and_gradient_fills() {
        let mut solid = Document::new(8, 8).unwrap();
        solid.add_fill_layer([10, 20, 30], "Solid", None, None);
        let bytes = document_to_psd(&solid).unwrap();
        let psd = ag_psd::read_psd(&bytes, &ReadOptions::default()).unwrap();
        assert!(matches!(
            psd.children.as_ref().unwrap()[0]
                .additional_info
                .vector_fill,
            Some(VectorContent::Color(_))
        ));
        let imported = psd_to_document(&bytes).unwrap();
        let layer = imported
            .doc
            .all_layers()
            .into_iter()
            .find_map(|id| imported.doc.find(id))
            .expect("solid fill layer");
        assert_eq!(layer.kind, LayerKind::Fill);
        assert_eq!(layer.fill.as_ref().unwrap().color, [10, 20, 30]);

        let mut gradient = Document::new(16, 1).unwrap();
        gradient.add_fill_layer(
            [0, 0, 0],
            "Ramp",
            Some(serde_json::json!({
                "type": "linear",
                "angle": 45,
                "stops": [{"at": 0, "color": [200, 10, 10]}, {"at": 1, "color": [10, 10, 200]}]
            })),
            None,
        );
        let bytes = document_to_psd(&gradient).unwrap();
        let psd = ag_psd::read_psd(&bytes, &ReadOptions::default()).unwrap();
        assert!(
            matches!(
                psd.children.as_ref().unwrap()[0]
                    .additional_info
                    .vector_fill,
                Some(VectorContent::SolidGradient { .. })
            ),
            "gradient fill should be written as a live GdFl record"
        );
        let imported = psd_to_document(&bytes).unwrap();
        assert_eq!(imported.doc.layer_count(), 1);
        let layer = imported
            .doc
            .all_layers()
            .into_iter()
            .find_map(|id| imported.doc.find(id))
            .expect("gradient fill layer");
        let live = layer
            .fill
            .as_ref()
            .and_then(|f| f.gradient.as_ref())
            .expect("live gradient spec");
        assert!(matches!(
            live.kind,
            guazzo_core::fillgradient::FillGradientType::Linear
        ));
        assert!((live.angle - 45.0).abs() < 1e-6);
        assert_eq!(live.stops.len(), 2);
        assert_eq!(live.stops[0].color, [200, 10, 10]);
        assert_eq!(live.stops[1].color, [10, 10, 200]);
        let rgba = imported.doc.composite().unwrap();
        assert!(rgba[0] > rgba[12], "left should be red, right blue");

        let mut radial = Document::new(16, 16).unwrap();
        radial.add_fill_layer(
            [0, 0, 0],
            "Radial",
            Some(serde_json::json!({
                "type": "radial",
                "angle": 0,
                "stops": [{"at": 0, "color": [255, 255, 255]}, {"at": 1, "color": [0, 0, 0]}]
            })),
            None,
        );
        let bytes = document_to_psd(&radial).unwrap();
        let imported = psd_to_document(&bytes).unwrap();
        let layer = imported
            .doc
            .all_layers()
            .into_iter()
            .find_map(|id| imported.doc.find(id))
            .expect("radial fill layer");
        let live = layer
            .fill
            .as_ref()
            .and_then(|f| f.gradient.as_ref())
            .expect("live radial gradient");
        assert!(matches!(
            live.kind,
            guazzo_core::fillgradient::FillGradientType::Radial
        ));
        assert_eq!(live.stops[0].color, [255, 255, 255]);
        assert_eq!(live.stops[1].color, [0, 0, 0]);
    }

    #[test]
    fn unsupported_adjustment_falls_back_to_a_flattened_image() {
        let mut doc = Document::new(8, 8).unwrap();
        let id = doc.add_background("Background");
        if let Some(layer) = doc.find_mut(id) {
            let mut px = vec![0u8; 8 * 8 * 4];
            for p in px.chunks_exact_mut(4) {
                p.copy_from_slice(&[200, 30, 40, 255]);
            }
            layer.grid.write_rect(0, 0, 8, 8, &px).unwrap();
        }
        doc.add_adjust_layer(serde_json::json!({"kind":"desaturate"}));
        let bytes = document_to_psd(&doc).unwrap();
        let psd = ag_psd::read_psd(&bytes, &ReadOptions::default()).unwrap();
        let children = psd.children.as_ref().expect("flattened children");
        assert_eq!(children.len(), 1);
        assert_eq!(
            children[0].additional_info.name.as_deref(),
            Some("Flattened")
        );
        let imported = psd_to_document(&bytes).unwrap();
        let rgba = imported.doc.composite().unwrap();
        assert_eq!(imported.doc.layer_count(), 1);
        assert!(rgba[0] < 120 && rgba[1] < 120 && rgba[2] < 120);
    }

    #[test]
    fn psd_export_flattens_a_filtered_layer_and_reports_the_limit() {
        let mut doc = Document::new(8, 8).unwrap();
        let id = doc.add_background("Background");
        if let Some(layer) = doc.find_mut(id) {
            let mut px = vec![0u8; 8 * 8 * 4];
            for (i, p) in px.chunks_exact_mut(4).enumerate() {
                p.copy_from_slice(&[(i * 17 % 256) as u8, 30, 40, 255]);
            }
            layer.grid.write_rect(0, 0, 8, 8, &px).unwrap();
            layer
                .filter_stack
                .push(guazzo_core::document::FilterRecipe {
                    id: "solarize".into(),
                    amount: 128.0,
                    enabled: true,
                });
        }
        let (bytes, notes) = document_to_psd_with_notes(&doc).unwrap();
        assert!(
            notes.iter().any(|n| n.contains("filter stack")),
            "{notes:?}"
        );
        let psd = ag_psd::read_psd(&bytes, &ReadOptions::default()).unwrap();
        let children = psd.children.as_ref().expect("flattened children");
        assert_eq!(children.len(), 1);
        assert_eq!(
            children[0].additional_info.name.as_deref(),
            Some("Flattened")
        );
        // The legacy signature is unchanged and still writes the same bytes.
        assert_eq!(document_to_psd(&doc).unwrap(), bytes);
    }

    fn lnk2_block_for_test(id: &str, data: &[u8]) -> Vec<u8> {
        lnk2_block(&[(id.to_string(), data.to_vec())])
    }

    #[test]
    fn exports_and_imports_smart_object_sources() {
        let source = vec![
            10, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 255, 100, 110, 120, 255,
        ];
        let mut doc = Document::new(4, 4).unwrap();
        let id = doc.add_background("Smart");
        if let Some(layer) = doc.find_mut(id) {
            layer.smart = Some(SmartSource {
                width: 2,
                height: 2,
                data: source.clone(),
            });
        }
        let bytes = document_to_psd(&doc).unwrap();
        let imported = psd_to_document(&bytes).unwrap();
        let layer = imported
            .doc
            .all_layers()
            .into_iter()
            .find_map(|id| imported.doc.find(id))
            .expect("smart layer imported");
        let smart = layer.smart.as_ref().expect("smart source attached");
        assert_eq!((smart.width, smart.height), (2, 2));
        assert_eq!(smart.data, source);
    }

    #[test]
    fn imports_embedded_smart_object_sources() {
        let guid = "00000000-0000-0000-0000-000000000001";
        let source = vec![
            255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 0, 255,
        ];
        let png = crate::codecs::encode_png(&source, 2, 2).unwrap();
        let pixels = vec![10u8; 4 * 4 * 4];
        let mut layer = AgLayer {
            top: Some(0.0),
            left: Some(0.0),
            bottom: Some(4.0),
            right: Some(4.0),
            image_data: Some(PixelData {
                width: 4,
                height: 4,
                data: pixels,
            }),
            ..Default::default()
        };
        layer.additional_info.name = Some("Smart".into());
        layer.additional_info.placed_layer = Some(PlacedLayer {
            id: guid.into(),
            layer_type: Some(PlacedLayerType::Raster),
            transform: vec![0.0, 0.0, 2.0, 0.0, 2.0, 2.0, 0.0, 2.0],
            width: Some(2.0),
            height: Some(2.0),
            ..Default::default()
        });
        let psd = Psd {
            width: 4.0,
            height: 4.0,
            channels: Some(4.0),
            bits_per_channel: Some(8.0),
            color_mode: Some(ColorMode::Rgb),
            children: Some(vec![layer]),
            linked_files: Some(vec![LinkedFile {
                id: guid.into(),
                name: "source.png".into(),
                file_type: Some("png ".into()),
                data: Some(png.clone()),
                ..Default::default()
            }]),
            ..Default::default()
        };
        let bytes = {
            let mut bytes = ag_psd::write_psd(&psd, &WriteOptions::default());
            bytes.extend(lnk2_block_for_test(guid, &png));
            bytes
        };
        let imported = psd_to_document(&bytes).unwrap();
        let layer_id = imported
            .doc
            .layer_ids_in(None)
            .into_iter()
            .find(|id| imported.doc.find(*id).is_some_and(|l| l.name == "Smart"))
            .expect("smart layer imported");
        let layer = imported.doc.find(layer_id).unwrap();
        let smart = layer.smart.as_ref().expect("smart source attached");
        assert_eq!((smart.width, smart.height), (2, 2));
        assert_eq!(smart.data, source);
    }

    #[test]
    fn exports_and_imports_pixel_layers() {
        let mut doc = Document::new(8, 6).unwrap();
        let id = doc.add_background("Background");
        if let Some(layer) = doc.find_mut(id) {
            let mut red = vec![0u8; 8 * 6 * 4];
            for px in red.chunks_exact_mut(4) {
                px.copy_from_slice(&[200, 30, 40, 255]);
            }
            layer.grid.write_rect(0, 0, 8, 6, &red).unwrap();
        }
        let bytes = document_to_psd(&doc).unwrap();
        let imported = psd_to_document(&bytes).unwrap();
        assert_eq!(imported.doc.width, 8);
        let rgba = imported.doc.composite().unwrap();
        assert_eq!(&rgba[0..4], &[200, 30, 40, 255]);
    }
    #[test]
    #[cfg(feature = "vendored-psd")]
    fn vector_mask_geometry_round_trips_through_psd() {
        let mut doc = Document::new(64, 32).unwrap();
        let id = doc.add_layer("Shape");
        if let Some(layer) = doc.find_mut(id) {
            layer.vector_paths = Some(serde_json::json!({
                "invert": false,
                "notLink": true,
                "disable": false,
                "fillStartsWithAllPixels": false,
                "paths": [{
                    "open": false,
                    "operation": "combine",
                    "fillRule": "non-zero",
                    "knots": [
                        [4.25, 5.5, 6.75, 8.125, 9.5, 11.25, true],
                        [12.75, 14.5, 15.25, 17.125, 18.5, 20.75, false]
                    ]
                }]
            }));
        }
        assert!(doc.find(id).unwrap().vector_paths.is_some());
        let bytes = document_to_psd(&doc).unwrap();
        assert!(bytes.windows(4).any(|w| w == b"vmsk"), "vmsk not written");
        let imported = psd_to_document(&bytes).unwrap();
        let _found = imported
            .doc
            .all_layers()
            .into_iter()
            .find(|id| imported.doc.find(*id).is_some_and(|l| l.name == "Shape"))
            .expect("imported shape layer");
        let imported_shape = imported.doc.find(_found).unwrap();
        let recipe = imported_shape
            .vector_paths
            .as_ref()
            .expect("vector paths read back");
        assert_eq!(recipe["notLink"], serde_json::json!(true));
        assert_eq!(recipe["paths"][0]["open"], serde_json::json!(false));
        assert_eq!(
            recipe["paths"][0]["operation"],
            serde_json::json!("combine")
        );
        assert_eq!(
            recipe["paths"][0]["fillRule"],
            serde_json::json!("non-zero")
        );
        let knots = recipe["paths"][0]["knots"].as_array().expect("knots");
        assert_eq!(knots.len(), 2);
        let wants = [
            [4.25, 5.5, 6.75, 8.125, 9.5, 11.25],
            [12.75, 14.5, 15.25, 17.125, 18.5, 20.75],
        ];
        for (index, (knot, want)) in knots.iter().zip(wants).enumerate() {
            let values = knot.as_array().expect("knot");
            for (axis, expected) in want.iter().enumerate() {
                let got = values[axis].as_f64().unwrap_or(f64::NAN);
                assert!((got - expected).abs() < 1e-2, "knot {index} axis {axis}");
            }
        }
        assert_eq!(knots[0][6], serde_json::json!(true));
        assert_eq!(knots[1][6], serde_json::json!(false));
        assert_eq!(imported.doc.width, 64);
        assert_eq!(imported.doc.height, 32);
        assert_eq!(imported.doc.composite().unwrap(), doc.composite().unwrap());
    }

    #[test]
    #[cfg(feature = "vendored-psd")]
    fn vector_mask_open_subtract_path_round_trips_through_psd() {
        let mut doc = Document::new(48, 24).unwrap();
        let id = doc.add_layer("Cutout");
        if let Some(layer) = doc.find_mut(id) {
            layer.vector_paths = Some(serde_json::json!({
                "invert": true,
                "paths": [{
                    "open": true,
                    "operation": "subtract",
                    "fillRule": "even-odd",
                    "knots": [[1.5, 2.25, 3.5, 4.75, 5.5, 6.25, true]]
                }]
            }));
        }
        let bytes = document_to_psd(&doc).unwrap();
        assert!(bytes.windows(4).any(|w| w == b"vmsk"), "vmsk not written");
        let imported = psd_to_document(&bytes).unwrap();
        let cutout = imported
            .doc
            .all_layers()
            .into_iter()
            .find(|id| imported.doc.find(*id).is_some_and(|l| l.name == "Cutout"))
            .expect("imported cutout layer");
        let recipe = imported
            .doc
            .find(cutout)
            .unwrap()
            .vector_paths
            .as_ref()
            .expect("paths");
        assert_eq!(recipe["invert"], serde_json::json!(true));
        assert_eq!(recipe["paths"][0]["open"], serde_json::json!(true));
        assert_eq!(
            recipe["paths"][0]["operation"],
            serde_json::json!("subtract")
        );
        assert_eq!(
            recipe["paths"][0]["fillRule"],
            serde_json::json!("even-odd")
        );
        assert_eq!(
            recipe["paths"][0]["knots"].as_array().map(|a| a.len()),
            Some(1)
        );
        assert_eq!(imported.doc.width, 48);
        assert_eq!(imported.doc.height, 24);
        assert_eq!(imported.doc.composite().unwrap(), doc.composite().unwrap());
    }
}
