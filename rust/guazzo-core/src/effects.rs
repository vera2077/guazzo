//! Layer styles as data and in Photoshop's render order.
//!
//! Port of `src/engine/effects.ts`: normalise the ag-psd record, measure the
//! style's reach for the padded composite rect, and stack the baked buffers in
//! the same order as the reference (shadow → outer glow → stroke → content →
//! inner shadow → inner glow → bevel).

use serde::Serialize;
use serde_json::Value;

use crate::effects_bake::{
    bake_gradient_overlay, bake_solid_fill, composite_over, make_bevel_layers,
    make_drop_shadow_layer, make_inner_glow_layer, make_inner_shadow_layer, make_outer_glow_layer,
    make_stroke_layer, unit_px, BevelSide, BevelSpec, GlowSpec, GradientOverlaySpec, GradientStop,
    RgbaBuffer, ShadowSpec, SolidFillSpec, StrokeSpec,
};

pub const EFFECT_MAX_PIXELS: i64 = 64_000_000;
pub const MAX_EFFECTS_PER_KIND: usize = 8;
pub const MAX_GRADIENT_STOPS: usize = 64;

#[derive(Debug, Clone, Copy, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EffectColour {
    pub r: f64,
    pub g: f64,
    pub b: f64,
}

impl EffectColour {
    fn from_value(v: Option<&Value>) -> Option<Self> {
        let v = v?;
        let obj = v.as_object()?;
        let r = obj.get("r").and_then(Value::as_f64);
        let g = obj.get("g").and_then(Value::as_f64);
        let b = obj.get("b").and_then(Value::as_f64);
        if r.is_none() && g.is_none() && b.is_none() {
            return None;
        }
        Some(Self {
            r: r.unwrap_or(0.0),
            g: g.unwrap_or(0.0),
            b: b.unwrap_or(0.0),
        })
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EffectShadow {
    pub enabled: Option<bool>,
    pub color: Option<EffectColour>,
    pub opacity: Option<f64>,
    pub angle: Option<f64>,
    pub distance: Option<f64>,
    pub size: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EffectGlow {
    pub enabled: Option<bool>,
    pub color: Option<EffectColour>,
    pub opacity: Option<f64>,
    pub size: Option<f64>,
    pub choke: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EffectFill {
    pub enabled: Option<bool>,
    pub color: Option<EffectColour>,
    pub opacity: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EffectStroke {
    pub enabled: Option<bool>,
    pub color: Option<EffectColour>,
    pub opacity: Option<f64>,
    pub size: Option<f64>,
    pub fill_type: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EffectGradientStop {
    pub color: Option<EffectColour>,
    pub location: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EffectGradient {
    pub enabled: Option<bool>,
    pub opacity: Option<f64>,
    pub angle: Option<f64>,
    pub reverse: bool,
    pub kind: Option<String>,
    pub color_stops: Vec<EffectGradientStop>,
    pub gradient_type: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EffectBevel {
    pub enabled: Option<bool>,
    pub size: Option<f64>,
    pub angle: Option<f64>,
    pub direction: Option<String>,
    pub highlight_color: Option<EffectColour>,
    pub highlight_opacity: Option<f64>,
    pub shadow_color: Option<EffectColour>,
    pub shadow_opacity: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LayerEffects {
    pub disabled: bool,
    pub drop_shadow: Vec<EffectShadow>,
    pub inner_shadow: Vec<EffectShadow>,
    pub outer_glow: Option<EffectGlow>,
    pub inner_glow: Option<EffectGlow>,
    pub bevel: Option<EffectBevel>,
    pub solid_fill: Vec<EffectFill>,
    pub gradient_overlay: Vec<EffectGradient>,
    pub stroke: Vec<EffectStroke>,
}

impl LayerEffects {
    pub fn is_empty(&self) -> bool {
        self.drop_shadow.is_empty()
            && self.inner_shadow.is_empty()
            && self.outer_glow.is_none()
            && self.inner_glow.is_none()
            && self.bevel.is_none()
            && self.solid_fill.is_empty()
            && self.gradient_overlay.is_empty()
            && self.stroke.is_empty()
    }
}

fn number_of(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64).filter(|n| n.is_finite())
}

fn pass_unit(out: &mut Option<f64>, src: &serde_json::Map<String, Value>, key: &str) {
    let n = unit_px(src.get(key), f64::NAN);
    if n.is_finite() {
        // A style reach is bounded by the canvas: 250 px is already very large.
        *out = Some(n.clamp(0.0, 250.0));
    }
}

fn normalize_shadow(v: &Value) -> Option<EffectShadow> {
    let src = v.as_object()?;
    let mut out = EffectShadow {
        enabled: if src.get("enabled") == Some(&Value::Bool(false)) {
            Some(false)
        } else {
            None
        },
        color: EffectColour::from_value(src.get("color")),
        opacity: number_of(src.get("opacity")),
        angle: number_of(src.get("angle")),
        distance: None,
        size: None,
    };
    pass_unit(&mut out.distance, src, "distance");
    pass_unit(&mut out.size, src, "size");
    if out.enabled.is_none()
        && out.color.is_none()
        && out.opacity.is_none()
        && out.angle.is_none()
        && out.distance.is_none()
        && out.size.is_none()
    {
        None
    } else {
        Some(out)
    }
}

fn normalize_glow(v: &Value) -> Option<EffectGlow> {
    let src = v.as_object()?;
    let mut out = EffectGlow {
        enabled: if src.get("enabled") == Some(&Value::Bool(false)) {
            Some(false)
        } else {
            None
        },
        color: EffectColour::from_value(src.get("color")),
        opacity: number_of(src.get("opacity")),
        size: None,
        choke: None,
    };
    pass_unit(&mut out.size, src, "size");
    pass_unit(&mut out.choke, src, "choke");
    if out.enabled.is_none()
        && out.color.is_none()
        && out.opacity.is_none()
        && out.size.is_none()
        && out.choke.is_none()
    {
        None
    } else {
        Some(out)
    }
}

pub fn normalize_layer_effects(raw: Option<&Value>) -> Option<LayerEffects> {
    let raw = raw?;
    let src = raw.as_object()?;
    let mut out = LayerEffects::default();

    let shadows = |v: Option<&Value>| -> Vec<EffectShadow> {
        v.and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .take(MAX_EFFECTS_PER_KIND)
                    .filter_map(normalize_shadow)
                    .collect()
            })
            .unwrap_or_default()
    };
    out.drop_shadow = shadows(src.get("dropShadow"));
    out.inner_shadow = shadows(src.get("innerShadow"));

    out.outer_glow = src.get("outerGlow").and_then(normalize_glow);
    out.inner_glow = src.get("innerGlow").and_then(normalize_glow);

    if let Some(b) = src.get("bevel").and_then(Value::as_object) {
        let mut bevel = EffectBevel {
            enabled: if b.get("enabled") == Some(&Value::Bool(false)) {
                Some(false)
            } else {
                None
            },
            size: None,
            angle: number_of(b.get("angle")),
            direction: b
                .get("direction")
                .and_then(Value::as_str)
                .map(str::to_string),
            highlight_color: EffectColour::from_value(b.get("highlightColor")),
            highlight_opacity: number_of(b.get("highlightOpacity")),
            shadow_color: EffectColour::from_value(b.get("shadowColor")),
            shadow_opacity: number_of(b.get("shadowOpacity")),
        };
        pass_unit(&mut bevel.size, b, "size");
        if bevel.enabled.is_some()
            || bevel.size.is_some()
            || bevel.angle.is_some()
            || bevel.direction.is_some()
            || bevel.highlight_color.is_some()
            || bevel.highlight_opacity.is_some()
            || bevel.shadow_color.is_some()
            || bevel.shadow_opacity.is_some()
        {
            out.bevel = Some(bevel);
        }
    }

    if let Some(list) = src.get("solidFill").and_then(Value::as_array) {
        out.solid_fill = list
            .iter()
            .take(MAX_EFFECTS_PER_KIND)
            .filter_map(|v| {
                let f = v.as_object()?;
                let fill = EffectFill {
                    enabled: if f.get("enabled") == Some(&Value::Bool(false)) {
                        Some(false)
                    } else {
                        None
                    },
                    color: EffectColour::from_value(f.get("color")),
                    opacity: number_of(f.get("opacity")),
                };
                if fill.enabled.is_some() || fill.color.is_some() || fill.opacity.is_some() {
                    Some(fill)
                } else {
                    None
                }
            })
            .collect();
    }

    if let Some(list) = src.get("gradientOverlay").and_then(Value::as_array) {
        out.gradient_overlay = list
            .iter()
            .take(MAX_EFFECTS_PER_KIND)
            .filter_map(|v| {
                let g = v.as_object()?;
                let mut grad = EffectGradient {
                    enabled: if g.get("enabled") == Some(&Value::Bool(false)) {
                        Some(false)
                    } else {
                        None
                    },
                    opacity: number_of(g.get("opacity")),
                    angle: number_of(g.get("angle")),
                    reverse: g.get("reverse") == Some(&Value::Bool(true)),
                    kind: g.get("type").and_then(Value::as_str).map(str::to_string),
                    ..Default::default()
                };
                if let Some(gradient) = g.get("gradient").and_then(Value::as_object) {
                    grad.gradient_type = gradient
                        .get("type")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    if let Some(raw_stops) = gradient.get("colorStops").and_then(Value::as_array) {
                        grad.color_stops = raw_stops
                            .iter()
                            .take(MAX_GRADIENT_STOPS)
                            .filter_map(|s| {
                                let st = s.as_object()?;
                                let color = EffectColour::from_value(st.get("color"))?;
                                Some(EffectGradientStop {
                                    color: Some(color),
                                    location: number_of(st.get("location")),
                                })
                            })
                            .collect();
                    }
                }
                if grad.enabled.is_some()
                    || grad.opacity.is_some()
                    || grad.angle.is_some()
                    || grad.reverse
                    || grad.kind.is_some()
                    || !grad.color_stops.is_empty()
                {
                    Some(grad)
                } else {
                    None
                }
            })
            .collect();
    }

    if let Some(list) = src.get("stroke").and_then(Value::as_array) {
        out.stroke = list
            .iter()
            .take(MAX_EFFECTS_PER_KIND)
            .filter_map(|v| {
                let s = v.as_object()?;
                let mut stroke = EffectStroke {
                    enabled: if s.get("enabled") == Some(&Value::Bool(false)) {
                        Some(false)
                    } else {
                        None
                    },
                    color: EffectColour::from_value(s.get("color")),
                    opacity: number_of(s.get("opacity")),
                    size: None,
                    fill_type: s
                        .get("fillType")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                };
                pass_unit(&mut stroke.size, s, "size");
                if stroke.enabled.is_some()
                    || stroke.color.is_some()
                    || stroke.opacity.is_some()
                    || stroke.size.is_some()
                    || stroke.fill_type.is_some()
                {
                    Some(stroke)
                } else {
                    None
                }
            })
            .collect();
    }

    if src.get("disabled") == Some(&Value::Bool(true)) {
        out.disabled = true;
    }
    if out.is_empty() && !out.disabled {
        None
    } else {
        Some(out)
    }
}

fn is_on(enabled: Option<bool>) -> bool {
    enabled != Some(false)
}

/// How far the rendered style can reach beyond the layer's own pixels.
pub fn effect_padding(fx: &LayerEffects) -> f64 {
    let shadow = fx
        .drop_shadow
        .iter()
        .find(|e| is_on(e.enabled) && e.color.is_some());
    let inner_shadow = fx
        .inner_shadow
        .iter()
        .find(|e| is_on(e.enabled) && e.color.is_some());
    let outer_glow = fx
        .outer_glow
        .as_ref()
        .filter(|e| is_on(e.enabled) && e.color.is_some());
    let inner_glow = fx
        .inner_glow
        .as_ref()
        .filter(|e| is_on(e.enabled) && e.color.is_some());
    let bevel = fx.bevel.as_ref().filter(|e| is_on(e.enabled));
    let stroke = fx.stroke.iter().find(|e| {
        is_on(e.enabled)
            && e.color.is_some()
            && e.fill_type.as_deref() != Some("gradient")
            && e.fill_type.as_deref() != Some("pattern")
    });
    let shadow_pad = shadow
        .map(|e| e.distance.unwrap_or(0.0) + e.size.unwrap_or(0.0))
        .unwrap_or(0.0);
    let inner_shadow_pad = inner_shadow
        .map(|e| e.distance.unwrap_or(0.0) + e.size.unwrap_or(0.0))
        .unwrap_or(0.0);
    let glow_pad = if let Some(g) = outer_glow {
        g.size.unwrap_or(0.0) + g.choke.unwrap_or(0.0)
    } else if let Some(g) = inner_glow {
        g.size.unwrap_or(0.0)
    } else {
        0.0
    };
    let bevel_pad = bevel.map(|b| b.size.unwrap_or(0.0)).unwrap_or(0.0);
    let stroke_pad = stroke.map(|s| s.size.unwrap_or(1.0)).unwrap_or(0.0);
    shadow_pad
        .max(inner_shadow_pad)
        .max(glow_pad)
        .max(bevel_pad)
        .max(stroke_pad)
        .ceil()
}

fn colour_u8(c: Option<EffectColour>) -> [f64; 3] {
    let c = c.unwrap_or_default();
    [c.r, c.g, c.b]
}

/// Render `content` with its layer styles applied.
pub fn render_layer_effects(content: RgbaBuffer, fx: &LayerEffects) -> Result<RgbaBuffer, String> {
    if fx.disabled {
        return Ok(content);
    }
    let shadow = fx
        .drop_shadow
        .iter()
        .find(|e| is_on(e.enabled) && e.color.is_some());
    let inner_shadow = fx
        .inner_shadow
        .iter()
        .find(|e| is_on(e.enabled) && e.color.is_some());
    let outer_glow = fx
        .outer_glow
        .as_ref()
        .filter(|e| is_on(e.enabled) && e.color.is_some());
    let inner_glow = fx
        .inner_glow
        .as_ref()
        .filter(|e| is_on(e.enabled) && e.color.is_some());
    let bevel = fx.bevel.as_ref().filter(|e| is_on(e.enabled));
    let fill = fx
        .solid_fill
        .iter()
        .find(|e| is_on(e.enabled) && e.color.is_some());
    let grad = fx.gradient_overlay.iter().find(|e| {
        is_on(e.enabled) && e.gradient_type.as_deref() != Some("noise") && !e.color_stops.is_empty()
    });
    let stroke = fx.stroke.iter().find(|e| {
        is_on(e.enabled)
            && e.color.is_some()
            && e.fill_type.as_deref() != Some("gradient")
            && e.fill_type.as_deref() != Some("pattern")
    });
    if shadow.is_none()
        && inner_shadow.is_none()
        && outer_glow.is_none()
        && inner_glow.is_none()
        && bevel.is_none()
        && fill.is_none()
        && grad.is_none()
        && stroke.is_none()
    {
        return Ok(content);
    }

    let area = content.width as i64 * content.height as i64;
    if area > EFFECT_MAX_PIXELS {
        return Err(format!(
            "psd: layer effects are too large to rasterise ({} × {})",
            content.width, content.height
        ));
    }

    let mut merged: Option<RgbaBuffer> = None;
    let mut over = |b: RgbaBuffer| {
        if let Some(m) = merged.as_mut() {
            composite_over(m, &b);
        } else {
            merged = Some(b);
        }
    };

    if let Some(sh) = shadow {
        let c = colour_u8(sh.color);
        over(make_drop_shadow_layer(
            &content,
            &ShadowSpec {
                r: c[0] as u8,
                g: c[1] as u8,
                b: c[2] as u8,
                opacity: sh.opacity.unwrap_or(1.0),
                angle_deg: sh.angle.unwrap_or(120.0),
                distance: sh.distance.unwrap_or(0.0),
                size: sh.size.unwrap_or(0.0),
            },
        ));
    }
    if let Some(g) = outer_glow {
        let c = colour_u8(g.color);
        over(make_outer_glow_layer(
            &content,
            &GlowSpec {
                r: c[0] as u8,
                g: c[1] as u8,
                b: c[2] as u8,
                opacity: g.opacity.unwrap_or(1.0),
                size: g.size.unwrap_or(0.0),
                choke: g.choke.unwrap_or(0.0),
            },
        ));
    }
    if let Some(st) = stroke {
        let c = colour_u8(st.color);
        over(make_stroke_layer(
            &content,
            &StrokeSpec {
                r: c[0] as u8,
                g: c[1] as u8,
                b: c[2] as u8,
                opacity: st.opacity.unwrap_or(1.0),
                size: st.size.unwrap_or(1.0),
            },
        ));
    }

    let mut content = content;
    if let Some(f) = fill {
        let c = colour_u8(f.color);
        content = bake_solid_fill(
            &content,
            &SolidFillSpec {
                r: c[0] as u8,
                g: c[1] as u8,
                b: c[2] as u8,
                opacity: f.opacity.unwrap_or(1.0),
            },
        );
    }
    if let Some(g) = grad {
        let mut max_loc = 0f64;
        for st in &g.color_stops {
            if let Some(l) = st.location {
                max_loc = max_loc.max(l);
            }
        }
        let scale = if max_loc > 100.0 { 4096.0 } else { 100.0 };
        let mut stops = Vec::new();
        for st in &g.color_stops {
            let Some(c) = st.color else { continue };
            let loc = st
                .location
                .map(|l| (l / scale).clamp(0.0, 1.0))
                .unwrap_or(0.0);
            stops.push(GradientStop {
                loc,
                r: c.r,
                g: c.g,
                b: c.b,
            });
        }
        if !stops.is_empty() {
            content = bake_gradient_overlay(
                &content,
                &GradientOverlaySpec {
                    stops,
                    angle_deg: g.angle.unwrap_or(90.0),
                    opacity: g.opacity.unwrap_or(1.0),
                    reverse: g.reverse,
                },
            );
        }
    }

    if let Some(m) = merged.as_mut() {
        composite_over(m, &content);
    } else {
        merged = Some(content.clone());
    }
    let mut merged = merged.expect("merged was set above");

    if let Some(sh) = inner_shadow {
        let c = colour_u8(sh.color);
        let layer = make_inner_shadow_layer(
            &content,
            &ShadowSpec {
                r: c[0] as u8,
                g: c[1] as u8,
                b: c[2] as u8,
                opacity: sh.opacity.unwrap_or(1.0),
                angle_deg: sh.angle.unwrap_or(120.0),
                distance: sh.distance.unwrap_or(0.0),
                size: sh.size.unwrap_or(0.0),
            },
        );
        composite_over(&mut merged, &layer);
    }
    if let Some(g) = inner_glow {
        let c = colour_u8(g.color);
        let layer = make_inner_glow_layer(
            &content,
            &GlowSpec {
                r: c[0] as u8,
                g: c[1] as u8,
                b: c[2] as u8,
                opacity: g.opacity.unwrap_or(1.0),
                size: g.size.unwrap_or(0.0),
                choke: g.choke.unwrap_or(0.0),
            },
        );
        composite_over(&mut merged, &layer);
    }
    if let Some(b) = bevel {
        let hc = colour_u8(b.highlight_color);
        let sc = colour_u8(b.shadow_color);
        let (hi, sh) = make_bevel_layers(
            &content,
            &BevelSpec {
                size: b.size.unwrap_or(3.0),
                angle_deg: b.angle.unwrap_or(90.0),
                highlight: BevelSide {
                    r: hc[0] as u8,
                    g: hc[1] as u8,
                    b: hc[2] as u8,
                    opacity: b.highlight_opacity.unwrap_or(1.0),
                },
                shadow: BevelSide {
                    r: sc[0] as u8,
                    g: sc[1] as u8,
                    b: sc[2] as u8,
                    opacity: b.shadow_opacity.unwrap_or(1.0),
                },
                invert: b.direction.as_deref() == Some("down"),
            },
        );
        composite_over(&mut merged, &hi);
        composite_over(&mut merged, &sh);
    }
    Ok(merged)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_camel_case_psd_styles() {
        let raw = serde_json::json!({
            "dropShadow": [{"enabled": true, "color": {"r": 0, "g": 0, "b": 0}, "opacity": 0.5, "angle": 120, "distance": {"units": "Pixels", "value": 4}, "size": {"units": "Pixels", "value": 6}}],
            "solidFill": [{"color": {"r": 255, "g": 0, "b": 0}, "opacity": 1}]
        });
        let fx = normalize_layer_effects(Some(&raw)).unwrap();
        assert_eq!(fx.drop_shadow.len(), 1);
        assert_eq!(fx.drop_shadow[0].distance, Some(4.0));
        assert_eq!(fx.solid_fill.len(), 1);
        assert_eq!(effect_padding(&fx), 10.0);
    }

    #[test]
    fn disabled_style_is_a_no_op() {
        let raw = serde_json::json!({"disabled": true, "dropShadow": [{"color": {"r": 0, "g": 0, "b": 0}, "size": 4}]});
        let fx = normalize_layer_effects(Some(&raw)).unwrap();
        let content = RgbaBuffer::new(2, 2);
        let out = render_layer_effects(content, &fx).unwrap();
        assert!(out.data.iter().all(|b| *b == 0));
    }

    #[test]
    fn colour_overlay_mixes_content() {
        let raw =
            serde_json::json!({"solidFill": [{"color": {"r": 255, "g": 0, "b": 0}, "opacity": 1}]});
        let fx = normalize_layer_effects(Some(&raw)).unwrap();
        let mut content = RgbaBuffer::new(1, 1);
        content.data.copy_from_slice(&[0, 0, 255, 255]);
        let out = render_layer_effects(content, &fx).unwrap();
        assert_eq!(&out.data[0..3], &[255, 0, 0]);
        assert_eq!(out.data[3], 255);
    }
}
