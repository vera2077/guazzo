//! Brush settings, seeded dab variation and grain.
//!
//! Port of `src/engine/brushsettings.ts`. Pure maths: no canvas, no state.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BrushControl {
    Off,
    Pressure,
    Tilt,
}

impl BrushControl {
    fn parse(s: &str) -> Option<Self> {
        match s {
            "pressure" => Some(Self::Pressure),
            "tilt" => Some(Self::Tilt),
            "off" => Some(Self::Off),
            _ => None,
        }
    }
    fn value(self, pressure: f64, tilt: f64) -> f64 {
        match self {
            Self::Pressure => pressure.clamp(0.0, 1.0),
            Self::Tilt => tilt.clamp(0.0, 1.0),
            Self::Off => 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GrainKind {
    Fine,
    Coarse,
    Chalk,
}

impl GrainKind {
    fn parse(s: &str) -> Option<Self> {
        match s {
            "fine" => Some(Self::Fine),
            "coarse" => Some(Self::Coarse),
            "chalk" => Some(Self::Chalk),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrushTip {
    pub size: f64,
    pub hardness: f64,
    pub spacing: f64,
    pub angle: f64,
    pub roundness: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrushShape {
    pub on: bool,
    pub size_jitter: f64,
    pub size_control: BrushControl,
    pub angle_jitter: f64,
    pub angle_control: BrushControl,
    pub roundness_jitter: f64,
    pub roundness_control: BrushControl,
    pub min_diameter: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrushScattering {
    pub on: bool,
    pub scatter: f64,
    pub both_axes: bool,
    pub count: f64,
    pub count_jitter: f64,
    pub control: BrushControl,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrushTexture {
    pub on: bool,
    pub grain: GrainKind,
    pub scale: f64,
    pub depth: f64,
    pub invert: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrushDual {
    pub on: bool,
    pub scale: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrushColour {
    pub on: bool,
    pub per_tip: bool,
    pub fg_bg: f64,
    pub hue: f64,
    pub saturation: f64,
    pub brightness: f64,
    pub purity: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrushTransfer {
    pub on: bool,
    pub opacity_jitter: f64,
    pub opacity_control: BrushControl,
    pub flow_jitter: f64,
    pub flow_control: BrushControl,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrushPose {
    pub on: bool,
    pub pressure: f64,
    pub tilt_x: f64,
    pub tilt_y: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BrushSettings {
    pub tip: BrushTip,
    pub shape: BrushShape,
    pub scattering: BrushScattering,
    pub texture: BrushTexture,
    pub dual: BrushDual,
    pub colour: BrushColour,
    pub transfer: BrushTransfer,
    pub pose: BrushPose,
    pub noise: f64,
    pub wet_edges: bool,
    pub build_up: bool,
    pub smoothing: f64,
    pub protect_texture: bool,
}

impl Default for BrushSettings {
    fn default() -> Self {
        Self {
            tip: BrushTip {
                size: 24.0,
                hardness: 80.0,
                spacing: 25.0,
                angle: 0.0,
                roundness: 100.0,
            },
            shape: BrushShape {
                on: false,
                size_jitter: 0.0,
                size_control: BrushControl::Off,
                angle_jitter: 0.0,
                angle_control: BrushControl::Off,
                roundness_jitter: 0.0,
                roundness_control: BrushControl::Off,
                min_diameter: 1.0,
            },
            scattering: BrushScattering {
                on: false,
                scatter: 0.0,
                both_axes: false,
                count: 1.0,
                count_jitter: 0.0,
                control: BrushControl::Off,
            },
            texture: BrushTexture {
                on: false,
                grain: GrainKind::Fine,
                scale: 100.0,
                depth: 50.0,
                invert: false,
            },
            dual: BrushDual {
                on: false,
                scale: 100.0,
            },
            colour: BrushColour {
                on: false,
                per_tip: false,
                fg_bg: 0.0,
                hue: 0.0,
                saturation: 0.0,
                brightness: 0.0,
                purity: 0.0,
            },
            transfer: BrushTransfer {
                on: false,
                opacity_jitter: 0.0,
                opacity_control: BrushControl::Off,
                flow_jitter: 0.0,
                flow_control: BrushControl::Off,
            },
            pose: BrushPose {
                on: false,
                pressure: 100.0,
                tilt_x: 0.0,
                tilt_y: 0.0,
            },
            noise: 0.0,
            wet_edges: false,
            build_up: false,
            smoothing: 10.0,
            protect_texture: false,
        }
    }
}

fn obj(v: Option<&Value>) -> Option<&serde_json::Map<String, Value>> {
    v.and_then(Value::as_object)
}

fn num(v: Option<&Value>, fallback: f64, min: f64, max: f64) -> f64 {
    let n = match v {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) => s.parse::<f64>().ok(),
        _ => None,
    }
    .unwrap_or(fallback);
    if !n.is_finite() {
        fallback
    } else {
        n.clamp(min, max)
    }
}

fn boolean(v: Option<&Value>, fallback: bool) -> bool {
    v.and_then(Value::as_bool).unwrap_or(fallback)
}

fn get<'a>(m: Option<&'a serde_json::Map<String, Value>>, k: &str) -> Option<&'a Value> {
    m.and_then(|m| m.get(k))
}

fn control(v: Option<&Value>, fallback: BrushControl) -> BrushControl {
    v.and_then(Value::as_str)
        .and_then(BrushControl::parse)
        .unwrap_or(fallback)
}

fn grain(v: Option<&Value>, fallback: GrainKind) -> GrainKind {
    v.and_then(Value::as_str)
        .and_then(GrainKind::parse)
        .unwrap_or(fallback)
}

/// Accept anything (old storage, a hand-edited file) and return a valid recipe.
pub fn normalize_brush_settings(raw: Option<&Value>) -> BrushSettings {
    let r = obj(raw);
    let d = BrushSettings::default();
    let tip = r.and_then(|r| obj(r.get("tip")));
    let shape = r.and_then(|r| obj(r.get("shape")));
    let scat = r.and_then(|r| obj(r.get("scattering")));
    let tex = r.and_then(|r| obj(r.get("texture")));
    let dual = r.and_then(|r| obj(r.get("dual")));
    let col = r.and_then(|r| obj(r.get("colour")));
    let tr = r.and_then(|r| obj(r.get("transfer")));
    let pose = r.and_then(|r| obj(r.get("pose")));

    BrushSettings {
        tip: BrushTip {
            size: num(get(tip, "size"), d.tip.size, 1.0, 300.0),
            hardness: num(get(tip, "hardness"), d.tip.hardness, 0.0, 100.0),
            spacing: num(get(tip, "spacing"), d.tip.spacing, 1.0, 200.0),
            angle: num(get(tip, "angle"), d.tip.angle, -180.0, 180.0),
            roundness: num(get(tip, "roundness"), d.tip.roundness, 5.0, 100.0),
        },
        shape: BrushShape {
            on: boolean(get(shape, "on"), d.shape.on),
            size_jitter: num(get(shape, "sizeJitter"), d.shape.size_jitter, 0.0, 100.0),
            size_control: control(get(shape, "sizeControl"), d.shape.size_control),
            angle_jitter: num(get(shape, "angleJitter"), d.shape.angle_jitter, 0.0, 100.0),
            angle_control: control(get(shape, "angleControl"), d.shape.angle_control),
            roundness_jitter: num(
                get(shape, "roundnessJitter"),
                d.shape.roundness_jitter,
                0.0,
                100.0,
            ),
            roundness_control: control(get(shape, "roundnessControl"), d.shape.roundness_control),
            min_diameter: num(get(shape, "minDiameter"), d.shape.min_diameter, 1.0, 100.0),
        },
        scattering: BrushScattering {
            on: boolean(get(scat, "on"), d.scattering.on),
            scatter: num(get(scat, "scatter"), d.scattering.scatter, 0.0, 100.0),
            both_axes: boolean(get(scat, "bothAxes"), d.scattering.both_axes),
            count: num(get(scat, "count"), d.scattering.count, 1.0, 20.0).round(),
            count_jitter: num(
                get(scat, "countJitter"),
                d.scattering.count_jitter,
                0.0,
                100.0,
            ),
            control: control(get(scat, "control"), d.scattering.control),
        },
        texture: BrushTexture {
            on: boolean(get(tex, "on"), d.texture.on),
            grain: grain(get(tex, "grain"), d.texture.grain),
            scale: num(get(tex, "scale"), d.texture.scale, 10.0, 400.0),
            depth: num(get(tex, "depth"), d.texture.depth, 1.0, 100.0),
            invert: boolean(get(tex, "invert"), d.texture.invert),
        },
        dual: BrushDual {
            on: boolean(get(dual, "on"), d.dual.on),
            scale: num(get(dual, "scale"), d.dual.scale, 5.0, 100.0),
        },
        colour: BrushColour {
            on: boolean(get(col, "on"), d.colour.on),
            per_tip: boolean(get(col, "perTip"), d.colour.per_tip),
            fg_bg: num(get(col, "fgBg"), d.colour.fg_bg, 0.0, 100.0),
            hue: num(get(col, "hue"), d.colour.hue, 0.0, 100.0),
            saturation: num(get(col, "saturation"), d.colour.saturation, 0.0, 100.0),
            brightness: num(get(col, "brightness"), d.colour.brightness, 0.0, 100.0),
            purity: num(get(col, "purity"), d.colour.purity, 0.0, 100.0),
        },
        transfer: BrushTransfer {
            on: boolean(get(tr, "on"), d.transfer.on),
            opacity_jitter: num(
                get(tr, "opacityJitter"),
                d.transfer.opacity_jitter,
                0.0,
                100.0,
            ),
            opacity_control: control(get(tr, "opacityControl"), d.transfer.opacity_control),
            flow_jitter: num(get(tr, "flowJitter"), d.transfer.flow_jitter, 0.0, 100.0),
            flow_control: control(get(tr, "flowControl"), d.transfer.flow_control),
        },
        pose: BrushPose {
            on: boolean(get(pose, "on"), d.pose.on),
            pressure: num(get(pose, "pressure"), d.pose.pressure, 0.0, 100.0),
            tilt_x: num(get(pose, "tiltX"), d.pose.tilt_x, -60.0, 60.0),
            tilt_y: num(get(pose, "tiltY"), d.pose.tilt_y, -60.0, 60.0),
        },
        noise: num(r.and_then(|m| m.get("noise")), d.noise, 0.0, 100.0),
        wet_edges: boolean(r.and_then(|m| m.get("wetEdges")), d.wet_edges),
        build_up: boolean(r.and_then(|m| m.get("buildUp")), d.build_up),
        smoothing: num(r.and_then(|m| m.get("smoothing")), d.smoothing, 0.0, 90.0),
        protect_texture: boolean(r.and_then(|m| m.get("protectTexture")), d.protect_texture),
    }
}

pub fn clone_brush_settings(s: &BrushSettings) -> BrushSettings {
    normalize_brush_settings(Some(
        &serde_json::to_value(s).expect("brush settings serialize"),
    ))
}

/// mulberry32: small, seeded, and identical across runs.
pub fn brush_random(seed: u32) -> impl FnMut() -> f64 {
    let mut a = seed;
    move || {
        a = a.wrapping_add(0x6d2b_79f5);
        let mut t = a;
        t = (t ^ (t >> 15)).wrapping_mul(t | 1);
        t ^= t.wrapping_add((t ^ (t >> 7)).wrapping_mul(t | 61));
        ((t ^ (t >> 14)) as f64) / 4_294_967_296.0
    }
}

fn hsl_of(r: f64, g: f64, b: f64) -> [f64; 3] {
    let (rn, gn, bn) = (r / 255.0, g / 255.0, b / 255.0);
    let max = rn.max(gn).max(bn);
    let min = rn.min(gn).min(bn);
    let l = (max + min) / 2.0;
    if max == min {
        return [0.0, 0.0, l];
    }
    let d = max - min;
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if max == rn {
        ((gn - bn) / d + if gn < bn { 6.0 } else { 0.0 }) / 6.0
    } else if max == gn {
        ((bn - rn) / d + 2.0) / 6.0
    } else {
        ((rn - gn) / d + 4.0) / 6.0
    };
    [h, s, l]
}

fn hsl_rgb(h: f64, s: f64, l: f64) -> [u8; 3] {
    let hue = ((h % 1.0) + 1.0) % 1.0;
    if s <= 0.0 {
        let v = (l * 255.0).round() as u8;
        return [v, v, v];
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let channel = |t: f64| -> f64 {
        let mut tt = t;
        if tt < 0.0 {
            tt += 1.0;
        }
        if tt > 1.0 {
            tt -= 1.0;
        }
        if tt < 1.0 / 6.0 {
            p + (q - p) * 6.0 * tt
        } else if tt < 1.0 / 2.0 {
            q
        } else if tt < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - tt) * 6.0
        } else {
            p
        }
    };
    [
        (channel(hue + 1.0 / 3.0) * 255.0).round() as u8,
        (channel(hue) * 255.0).round() as u8,
        (channel(hue - 1.0 / 3.0) * 255.0).round() as u8,
    ]
}

#[derive(Debug, Clone, PartialEq)]
pub struct DabBase {
    pub x: f64,
    pub y: f64,
    pub radius: f64,
    pub alpha: f64,
    pub color: [u8; 3],
    pub pressure: f64,
    /// 0..1, how far the pen is tilted from vertical.
    pub tilt: f64,
    pub direction: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DabVariant {
    pub x: f64,
    pub y: f64,
    pub radius: f64,
    pub ratio: f64,
    pub angle: f64,
    pub alpha: f64,
    pub color: [u8; 3],
}

fn jitter_colour(c: &BrushColour, base: [u8; 3], rnd: &mut dyn FnMut() -> f64) -> [u8; 3] {
    let (mut r, mut g, mut b) = (base[0] as f64, base[1] as f64, base[2] as f64);
    if c.fg_bg > 0.0 {
        let t = (c.fg_bg / 100.0) * rnd();
        r += (245.0 - r) * t;
        g += (245.0 - g) * t;
        b += (240.0 - b) * t;
    }
    if c.hue == 0.0 && c.saturation == 0.0 && c.brightness == 0.0 && c.purity == 0.0 {
        return [r.round() as u8, g.round() as u8, b.round() as u8];
    }
    let [mut h, mut sat, mut lum] = hsl_of(r, g, b);
    if c.hue > 0.0 {
        h += ((rnd() * 2.0 - 1.0) * (c.hue / 100.0)) / 2.0;
    }
    if c.saturation > 0.0 {
        sat += (rnd() * 2.0 - 1.0) * (c.saturation / 100.0);
    }
    if c.brightness > 0.0 {
        lum += (rnd() * 2.0 - 1.0) * (c.brightness / 100.0) * 0.5;
    }
    if c.purity > 0.0 {
        sat += ((1.0 - sat) * c.purity) / 100.0;
    }
    hsl_rgb(h, sat.clamp(0.0, 1.0), lum.clamp(0.0, 1.0))
}

/// Turn one cursor position into the dabs to stamp.
pub fn dab_variation(
    s: &BrushSettings,
    base: &DabBase,
    rnd: &mut dyn FnMut() -> f64,
) -> Vec<DabVariant> {
    let pressure = if s.pose.on {
        s.pose.pressure / 100.0
    } else {
        base.pressure
    };
    let tilt = if s.pose.on {
        (s.pose.tilt_x.hypot(s.pose.tilt_y) / 60.0).min(1.0)
    } else {
        base.tilt
    };
    let b = DabBase {
        pressure,
        tilt,
        ..base.clone()
    };

    let count = if s.scattering.on {
        (s.scattering.count * (1.0 - (s.scattering.count_jitter / 100.0) * rnd()))
            .round()
            .max(1.0)
    } else {
        1.0
    };
    let count = (count as i64).clamp(1, 20);

    let scat_scale = if s.scattering.on {
        s.scattering.control.value(b.pressure, b.tilt)
    } else {
        0.0
    };
    let radius_base = b.radius.max(0.5);
    let spread = (s.scattering.scatter / 100.0) * radius_base * 2.0 * scat_scale;

    let mut out = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let mut radius = radius_base;
        if s.shape.on {
            let size_amt =
                (s.shape.size_jitter / 100.0) * s.shape.size_control.value(b.pressure, b.tilt);
            radius = (radius_base * s.shape.min_diameter / 50.0)
                .max(radius_base * (1.0 - size_amt * rnd()));
        }

        let mut angle = s.tip.angle * std::f64::consts::PI / 180.0;
        let mut ratio = s.tip.roundness / 100.0;
        if s.shape.on {
            let ang_amt =
                (s.shape.angle_jitter / 100.0) * s.shape.angle_control.value(b.pressure, b.tilt);
            angle += (rnd() * 2.0 - 1.0) * ang_amt * std::f64::consts::PI;
            let round_amt = (s.shape.roundness_jitter / 100.0)
                * s.shape.roundness_control.value(b.pressure, b.tilt);
            ratio *= (1.0 - round_amt * rnd()).max(0.05);
        }
        ratio = ratio.clamp(0.05, 1.0);

        let (mut dx, mut dy) = (0.0, 0.0);
        if spread > 0.0 {
            dx = (rnd() * 2.0 - 1.0) * spread;
            if s.scattering.both_axes {
                dy = (rnd() * 2.0 - 1.0) * spread;
            }
        }

        let mut alpha = b.alpha;
        if s.transfer.on {
            let op_amt = (s.transfer.opacity_jitter / 100.0)
                * s.transfer.opacity_control.value(b.pressure, b.tilt);
            let fl_amt = (s.transfer.flow_jitter / 100.0)
                * s.transfer.flow_control.value(b.pressure, b.tilt);
            alpha *= (1.0 - op_amt.max(fl_amt) * rnd()).max(0.0);
        }

        let color = if s.colour.on {
            jitter_colour(&s.colour, b.color, rnd)
        } else {
            b.color
        };
        out.push(DabVariant {
            x: b.x + dx,
            y: b.y + dy,
            radius,
            ratio,
            angle,
            alpha,
            color,
        });
    }
    out
}

const GRAIN_SIZE: usize = 64;

fn value_noise(seed: u32) -> Vec<u8> {
    let mut rnd = brush_random(seed);
    (0..GRAIN_SIZE * GRAIN_SIZE)
        .map(|_| (rnd() * 255.0).round() as u8)
        .collect()
}

fn build_grain(kind: GrainKind) -> Vec<u8> {
    match kind {
        GrainKind::Coarse => {
            let cells = 8;
            let small = value_noise(0x51a7);
            let mut data = vec![0u8; GRAIN_SIZE * GRAIN_SIZE];
            for y in 0..GRAIN_SIZE {
                for x in 0..GRAIN_SIZE {
                    let sx = (y * cells / GRAIN_SIZE) * cells + (x * cells / GRAIN_SIZE);
                    data[y * GRAIN_SIZE + x] = small[sx];
                }
            }
            data
        }
        GrainKind::Chalk => {
            let fine = value_noise(0x9e3d);
            fine.into_iter()
                .map(|v| {
                    if v < 110 {
                        0
                    } else if v > 190 {
                        255
                    } else {
                        v
                    }
                })
                .collect()
        }
        GrainKind::Fine => value_noise(0x2f19),
    }
}

static FINE: OnceLock<Vec<u8>> = OnceLock::new();
static COARSE: OnceLock<Vec<u8>> = OnceLock::new();
static CHALK: OnceLock<Vec<u8>> = OnceLock::new();

/// A tileable grain texture; deterministic per kind so preview and stroke agree.
pub fn grain_texture(kind: GrainKind) -> &'static [u8] {
    let cell = match kind {
        GrainKind::Fine => &FINE,
        GrainKind::Coarse => &COARSE,
        GrainKind::Chalk => &CHALK,
    };
    cell.get_or_init(|| build_grain(kind))
}

/// Sample the grain at a document pixel; returns a 0..1 alpha multiplier.
pub fn grain_at(data: &[u8], x: f64, y: f64, scale: f64, depth: f64, invert: bool) -> f64 {
    let s = (scale / 100.0).max(0.1);
    let gx = (((x / s) as i64) & (GRAIN_SIZE as i64 - 1)) as usize;
    let gy = (((y / s) as i64) & (GRAIN_SIZE as i64 - 1)) as usize;
    let mut v = data[gy * GRAIN_SIZE + gx] as f64 / 255.0;
    if invert {
        v = 1.0 - v;
    }
    1.0 - (depth / 100.0) * (1.0 - v)
}

/// The default recipe, exposed for callers that do not want JSON.
pub fn default_brush_settings() -> BrushSettings {
    BrushSettings::default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn base() -> DabBase {
        DabBase {
            x: 100.0,
            y: 100.0,
            radius: 20.0,
            alpha: 255.0,
            color: [10, 20, 30],
            pressure: 1.0,
            tilt: 0.0,
            direction: None,
        }
    }

    fn settings(patch: impl Fn(&mut BrushSettings)) -> BrushSettings {
        let mut s = clone_brush_settings(&BrushSettings::default());
        patch(&mut s);
        s
    }

    #[test]
    fn junk_becomes_the_default() {
        let raw = json!({"tip": {"size": "wide", "hardness": 900}, "scattering": {"count": -3}, "noise": "lots"});
        let s = normalize_brush_settings(Some(&raw));
        assert_eq!(s.tip.size, 24.0);
        assert_eq!(s.tip.hardness, 100.0);
        assert_eq!(s.scattering.count, 1.0);
        assert_eq!(s.noise, 0.0);
        assert_eq!(normalize_brush_settings(None).tip.spacing, 25.0);
    }

    #[test]
    fn scatter_count_stamps_that_many_dabs() {
        let s = settings(|s| {
            s.scattering.on = true;
            s.scattering.count = 3.0;
        });
        let mut r = brush_random(7);
        let dabs = dab_variation(&s, &base(), &mut r);
        assert_eq!(dabs.len(), 3);
        assert!(dabs.iter().all(|d| d.x == 100.0 && d.y == 100.0));
    }

    #[test]
    fn both_axes_controls_vertical_scatter() {
        let flat = settings(|s| {
            s.scattering.on = true;
            s.scattering.scatter = 100.0;
            s.scattering.both_axes = false;
        });
        let mut r = brush_random(3);
        let one = dab_variation(&flat, &base(), &mut r);
        assert_ne!(one[0].x, 100.0);
        assert_eq!(one[0].y, 100.0);
        let both = settings(|s| {
            s.scattering.on = true;
            s.scattering.scatter = 100.0;
            s.scattering.both_axes = true;
        });
        let moved = (0..12).any(|i| {
            let mut r = brush_random(100 + i);
            dab_variation(&both, &base(), &mut r)[0].y != 100.0
        });
        assert!(moved);
    }

    #[test]
    fn size_jitter_respects_the_minimum_diameter() {
        let s = settings(|s| {
            s.shape.on = true;
            s.shape.size_jitter = 100.0;
            s.shape.min_diameter = 10.0;
        });
        let floor = 20.0 * 10.0 / 50.0;
        for i in 0..40 {
            let mut r = brush_random(i);
            let d = &dab_variation(&s, &base(), &mut r)[0];
            assert!(d.radius >= floor - 1e-9);
            assert!(d.radius <= 20.0 + 1e-9);
        }
    }

    #[test]
    fn pressure_control_bounds_the_jitter() {
        let on = settings(|s| {
            s.shape.on = true;
            s.shape.size_jitter = 100.0;
            s.shape.size_control = BrushControl::Pressure;
            s.shape.min_diameter = 10.0;
        });
        let radii = |pressure: f64| -> Vec<f64> {
            (0..60)
                .map(|i| {
                    let mut r = brush_random(i);
                    dab_variation(&on, &DabBase { pressure, ..base() }, &mut r)[0].radius
                })
                .collect()
        };
        let light = radii(0.2).into_iter().fold(f64::INFINITY, f64::min);
        let heavy = radii(1.0).into_iter().fold(f64::INFINITY, f64::min);
        assert!(light >= 16.0 - 1e-9);
        assert!(heavy <= 4.0 + 1e-9);
        assert!(light > heavy);
    }

    #[test]
    fn a_seed_replays_the_same_dabs() {
        let s = settings(|s| {
            s.scattering.on = true;
            s.scattering.count = 3.0;
            s.scattering.scatter = 60.0;
            s.shape.on = true;
            s.shape.angle_jitter = 40.0;
            s.colour.on = true;
            s.colour.hue = 20.0;
        });
        let mut r1 = brush_random(42);
        let mut r2 = brush_random(42);
        assert_eq!(
            dab_variation(&s, &base(), &mut r1),
            dab_variation(&s, &base(), &mut r2)
        );
    }

    #[test]
    fn grain_is_deterministic_and_in_range() {
        let fine = grain_texture(GrainKind::Fine);
        assert_eq!(fine.len(), 64 * 64);
        assert_eq!(grain_texture(GrainKind::Fine), fine);
        assert_ne!(grain_texture(GrainKind::Coarse), fine);
        for kind in [GrainKind::Fine, GrainKind::Coarse, GrainKind::Chalk] {
            let tex = grain_texture(kind);
            let v = grain_at(tex, 12.0, 30.0, 1.0, 1.0, false);
            assert!((0.0..=1.0).contains(&v));
            assert_eq!(grain_at(tex, 12.0, 30.0, 1.0, 1.0, false), v);
        }
        assert_eq!(grain_at(fine, 3.0, 3.0, 1.0, 0.0, false), 1.0);
        let full = grain_at(fine, 3.0, 3.0, 1.0, 100.0, false);
        assert!((grain_at(fine, 3.0, 3.0, 1.0, 100.0, true) - (1.0 - full)).abs() < 1e-9);
        assert!(grain_at(fine, 3.0, 3.0, 1.0, 50.0, false) > 0.5);
    }

    #[test]
    fn colour_jitter_stays_in_range() {
        let s = settings(|s| {
            s.colour.on = true;
            s.colour.hue = 60.0;
            s.colour.saturation = 50.0;
            s.colour.brightness = 40.0;
        });
        for i in 0..20 {
            let mut r = brush_random(i);
            let d = &dab_variation(&s, &base(), &mut r)[0];
            assert!((0.0..=255.0).contains(&d.alpha));
        }
    }
}
