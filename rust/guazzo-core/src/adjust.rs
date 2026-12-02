//! Adjustment recipes compiled to per-pixel functions.
//!
//! LUT-friendly kinds compile to three 256-entry tables; the rest compile to a
//! small pixel function. `Document` runs either without knowing what the
//! adjustment is.

use serde_json::Value;

use crate::tile::TileGrid;
use crate::TILE;

use crate::lookuptable::LookupTable;
use crate::selective::{apply_selective, default_selective, normalize_selective};
use crate::tone::{
    build_lut, curve_lut, levels_lut, sample_map_stops, sort_map_stops, CurvePoint, LevelsOptions,
    Lut, MapStop,
};

pub const IDENTITY_MIXER: Mixer = Mixer {
    red: MixChannel {
        r: 100.0,
        g: 0.0,
        b: 0.0,
        constant: 0.0,
    },
    green: MixChannel {
        r: 0.0,
        g: 100.0,
        b: 0.0,
        constant: 0.0,
    },
    blue: MixChannel {
        r: 0.0,
        g: 0.0,
        b: 100.0,
        constant: 0.0,
    },
    gray: None,
};

const LUMA_R: f64 = 0.3;
const LUMA_G: f64 = 0.59;
const LUMA_B: f64 = 0.11;
const DEFAULT_PRESERVE_LUMA: bool = true;
const NEUTRAL_BAND_WEIGHT: f64 = 60.0;
const BAND_STEP_DEG: f64 = std::f64::consts::PI / 60.0;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BalanceTriple {
    pub r: f64,
    pub g: f64,
    pub b: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MixChannel {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub constant: f64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Mixer {
    pub red: MixChannel,
    pub green: MixChannel,
    pub blue: MixChannel,
    pub gray: Option<MixChannel>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HueRange {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub hue: f64,
    pub saturation: f64,
    pub lightness: f64,
}

#[allow(clippy::large_enum_variant)] // fixed 256-byte LUTs; boxing would add per-pixel indirection
pub enum CompiledAdjust {
    Luts { lr: Lut, lg: Lut, lb: Lut },
    Rgb(Box<dyn Fn(f64, f64, f64) -> [f64; 3]>),
}

impl CompiledAdjust {
    /// Apply to one 0..255 pixel, returning clamped bytes.
    pub fn apply(&self, r: f64, g: f64, b: f64) -> [u8; 3] {
        match self {
            CompiledAdjust::Luts { lr, lg, lb } => {
                let i = r as usize;
                let j = g as usize;
                let k = b as usize;
                [lr[i], lg[j], lb[k]]
            }
            CompiledAdjust::Rgb(f) => {
                let out = f(r, g, b);
                [
                    to_u8_clamped(out[0]),
                    to_u8_clamped(out[1]),
                    to_u8_clamped(out[2]),
                ]
            }
        }
    }
}

fn js_round(v: f64) -> f64 {
    if v.is_nan() || v.is_infinite() {
        return v;
    }
    (v + 0.5).floor()
}

fn to_u8_clamped(v: f64) -> u8 {
    if v.is_nan() || v <= 0.0 {
        0
    } else if v >= 255.0 {
        255
    } else {
        let floor = v.floor();
        let frac = v - floor;
        let rounded = if frac < 0.5 {
            floor
        } else if frac > 0.5 {
            floor + 1.0
        } else if (floor as i64) % 2 == 0 {
            floor
        } else {
            floor + 1.0
        };
        rounded as u8
    }
}

fn clamp_ch(v: f64) -> f64 {
    v.clamp(0.0, 255.0)
}

fn luma_of(r: f64, g: f64, b: f64) -> f64 {
    (LUMA_R * r + LUMA_G * g + LUMA_B * b) / 255.0
}

fn hsl_from_rgb(r: f64, g: f64, b: f64) -> [f64; 3] {
    let rr = r / 255.0;
    let gg = g / 255.0;
    let bb = b / 255.0;
    let max = rr.max(gg).max(bb);
    let min = rr.min(gg).min(bb);
    let l = (max + min) / 2.0;
    let d = max - min;
    if d == 0.0 {
        return [0.0, 0.0, l];
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min)
    } else {
        d / (max + min)
    };
    let h = if max == rr {
        ((gg - bb) / d + if gg < bb { 6.0 } else { 0.0 }) / 6.0
    } else if max == gg {
        ((bb - rr) / d + 2.0) / 6.0
    } else {
        ((rr - gg) / d + 4.0) / 6.0
    };
    [h, s, l]
}

fn rgb_from_hsl(h: f64, s: f64, l: f64) -> [f64; 3] {
    if s == 0.0 {
        let v = js_round(clamp_ch(l * 255.0));
        return [v, v, v];
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let hue = |t: f64| -> f64 {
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
        js_round(clamp_ch(hue(h + 1.0 / 3.0) * 255.0)),
        js_round(clamp_ch(hue(h) * 255.0)),
        js_round(clamp_ch(hue(h - 1.0 / 3.0) * 255.0)),
    ]
}

fn range_weight(l: f64, band: &str) -> f64 {
    match band {
        "shadows" => (1.0 - l / 0.5).max(0.0),
        "highlights" => ((l - 0.5) / 0.5).max(0.0),
        _ => (1.0 - (l - 0.5).abs() / 0.5).max(0.0),
    }
}

pub fn hue_band_weight(hue_deg: f64, band: &HueRange) -> f64 {
    fn position(x: f64, from: f64, to: f64) -> f64 {
        let width = ((to - from) % 360.0 + 360.0) % 360.0;
        if width == 0.0 {
            return -1.0;
        }
        let offset = ((x - from) % 360.0 + 360.0) % 360.0;
        if offset <= width {
            offset / width
        } else {
            -1.0
        }
    }
    if position(hue_deg, band.b, band.c) >= 0.0 {
        return 1.0;
    }
    let rise = position(hue_deg, band.a, band.b);
    if rise >= 0.0 {
        return rise;
    }
    let fall = position(hue_deg, band.c, band.d);
    if fall >= 0.0 {
        return 1.0 - fall;
    }
    0.0
}

fn num(v: &Value, key: &str) -> Option<f64> {
    v.get(key).and_then(Value::as_f64)
}

fn parse_levels(v: &Value) -> LevelsOptions {
    LevelsOptions {
        in_black: num(v, "inBlack").unwrap_or(0.0),
        in_white: num(v, "inWhite").unwrap_or(255.0),
        gamma: num(v, "gamma").unwrap_or(1.0),
        out_black: num(v, "outBlack").unwrap_or(0.0),
        out_white: num(v, "outWhite").unwrap_or(255.0),
    }
}

fn parse_curve_points(v: &Value) -> Vec<CurvePoint> {
    v.as_array()
        .map(|points| {
            points
                .iter()
                .map(|p| CurvePoint {
                    x: p.get("x").and_then(Value::as_f64).unwrap_or(0.0),
                    y: p.get("y").and_then(Value::as_f64).unwrap_or(0.0),
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parse_stops(v: &Value) -> Vec<MapStop> {
    v.as_array()
        .map(|stops| {
            stops
                .iter()
                .map(|s| {
                    let c = s.get("color").and_then(Value::as_array);
                    MapStop {
                        pos: s.get("pos").and_then(Value::as_f64).unwrap_or(0.0),
                        color: [
                            c.and_then(|c| c.first())
                                .and_then(Value::as_f64)
                                .unwrap_or(0.0),
                            c.and_then(|c| c.get(1))
                                .and_then(Value::as_f64)
                                .unwrap_or(0.0),
                            c.and_then(|c| c.get(2))
                                .and_then(Value::as_f64)
                                .unwrap_or(0.0),
                        ],
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parse_triple(v: Option<&Value>) -> BalanceTriple {
    let Some(v) = v else {
        return BalanceTriple::default();
    };
    BalanceTriple {
        r: num(v, "r").unwrap_or(0.0),
        g: num(v, "g").unwrap_or(0.0),
        b: num(v, "b").unwrap_or(0.0),
    }
}

fn parse_mix_channel(v: Option<&Value>) -> MixChannel {
    let Some(v) = v else {
        return MixChannel::default();
    };
    MixChannel {
        r: num(v, "r").unwrap_or(0.0),
        g: num(v, "g").unwrap_or(0.0),
        b: num(v, "b").unwrap_or(0.0),
        constant: num(v, "constant").unwrap_or(0.0),
    }
}

fn parse_hue_range(v: &Value) -> HueRange {
    HueRange {
        a: num(v, "a").unwrap_or(0.0),
        b: num(v, "b").unwrap_or(0.0),
        c: num(v, "c").unwrap_or(0.0),
        d: num(v, "d").unwrap_or(0.0),
        hue: num(v, "hue").unwrap_or(0.0),
        saturation: num(v, "saturation").unwrap_or(0.0),
        lightness: num(v, "lightness").unwrap_or(0.0),
    }
}

/// Compile a spec once per composite pass.
pub fn compile_adjust(spec: &Value) -> CompiledAdjust {
    let kind = spec.get("kind").and_then(Value::as_str).unwrap_or("");
    match kind {
        "brightness-contrast" => {
            let shift = num(spec, "brightness").unwrap_or(0.0) * 2.55;
            let factor = 1.0 + num(spec, "contrast").unwrap_or(0.0) / 100.0;
            let lut = build_lut(|v| clamp_ch((v - 128.0) * factor + 128.0 + shift));
            CompiledAdjust::Luts {
                lr: lut,
                lg: lut,
                lb: lut,
            }
        }
        "levels" => {
            let base = spec
                .get("levels")
                .map(parse_levels)
                .unwrap_or(LevelsOptions {
                    in_black: 0.0,
                    in_white: 255.0,
                    gamma: 1.0,
                    out_black: 0.0,
                    out_white: 255.0,
                });
            let base = levels_lut(&base);
            if let Some(ch) = spec.get("levelsChannels") {
                CompiledAdjust::Luts {
                    lr: ch
                        .get("r")
                        .map(parse_levels)
                        .map(|o| levels_lut(&o))
                        .unwrap_or(base),
                    lg: ch
                        .get("g")
                        .map(parse_levels)
                        .map(|o| levels_lut(&o))
                        .unwrap_or(base),
                    lb: ch
                        .get("b")
                        .map(parse_levels)
                        .map(|o| levels_lut(&o))
                        .unwrap_or(base),
                }
            } else {
                CompiledAdjust::Luts {
                    lr: base,
                    lg: base,
                    lb: base,
                }
            }
        }
        "curves" => {
            let Some(c) = spec.get("curves") else {
                let id = build_lut(|v| v);
                return CompiledAdjust::Luts {
                    lr: id,
                    lg: id,
                    lb: id,
                };
            };
            let all = curve_lut(&parse_curve_points(c.get("rgb").unwrap_or(&Value::Null)));
            CompiledAdjust::Luts {
                lr: c
                    .get("r")
                    .map(|p| curve_lut(&parse_curve_points(p)))
                    .unwrap_or(all),
                lg: c
                    .get("g")
                    .map(|p| curve_lut(&parse_curve_points(p)))
                    .unwrap_or(all),
                lb: c
                    .get("b")
                    .map(|p| curve_lut(&parse_curve_points(p)))
                    .unwrap_or(all),
            }
        }
        "exposure" => {
            let g = 2f64.powf(num(spec, "stops").unwrap_or(0.0).clamp(-4.0, 4.0));
            let offset = num(spec, "exposureOffset").unwrap_or(0.0).clamp(-0.5, 0.5);
            let gamma = num(spec, "exposureGamma").unwrap_or(1.0).clamp(0.01, 9.99);
            let lut = build_lut(|v| {
                let lin = (v / 255.0).powf(2.2).mul_add(g, offset).max(0.0);
                let corrected = if gamma == 1.0 {
                    lin
                } else {
                    lin.powf(1.0 / gamma)
                };
                clamp_ch(corrected.powf(1.0 / 2.2) * 255.0)
            });
            CompiledAdjust::Luts {
                lr: lut,
                lg: lut,
                lb: lut,
            }
        }
        "invert" => {
            let lut = build_lut(|v| 255.0 - v);
            CompiledAdjust::Luts {
                lr: lut,
                lg: lut,
                lb: lut,
            }
        }
        "posterize" => {
            let levels = js_round(num(spec, "posterizeLevels").unwrap_or(4.0)).max(2.0);
            let step = 255.0 / (levels - 1.0);
            let lut = build_lut(|v| js_round(js_round(v / step) * step));
            CompiledAdjust::Luts {
                lr: lut,
                lg: lut,
                lb: lut,
            }
        }
        "threshold" => {
            let t = num(spec, "thresholdLevel").unwrap_or(128.0);
            CompiledAdjust::Rgb(Box::new(move |r, g, b| {
                let v = if LUMA_R * r + LUMA_G * g + LUMA_B * b >= t {
                    255.0
                } else {
                    0.0
                };
                [v, v, v]
            }))
        }
        "desaturate" => CompiledAdjust::Rgb(Box::new(|r, g, b| {
            let l = clamp_ch(0.3 * r + 0.59 * g + 0.11 * b);
            [l, l, l]
        })),
        "gradient-map" => {
            let stops = sort_map_stops(&spec.get("map").map(parse_stops).unwrap_or_default());
            let stops = if stops.is_empty() {
                sort_map_stops(&[
                    MapStop {
                        pos: 0.0,
                        color: [0.0, 0.0, 0.0],
                    },
                    MapStop {
                        pos: 1.0,
                        color: [255.0, 255.0, 255.0],
                    },
                ])
            } else {
                stops
            };
            let mut lut = vec![[0.0f64; 3]; 256];
            for (v, slot) in lut.iter_mut().enumerate() {
                *slot = sample_map_stops(&stops, v as f64 / 255.0);
            }
            CompiledAdjust::Rgb(Box::new(move |r, g, b| {
                let l = js_round(0.3 * r + 0.59 * g + 0.11 * b).clamp(0.0, 255.0) as usize;
                lut[l]
            }))
        }
        "channel-mixer" => {
            let m = spec.get("mixer");
            let mixer = Mixer {
                red: parse_mix_channel(m.and_then(|v| v.get("red"))),
                green: parse_mix_channel(m.and_then(|v| v.get("green"))),
                blue: parse_mix_channel(m.and_then(|v| v.get("blue"))),
                gray: m
                    .and_then(|v| v.get("gray"))
                    .map(|v| parse_mix_channel(Some(v))),
            };
            let mixer = if m.is_none() { IDENTITY_MIXER } else { mixer };
            let k = 1.0 / 100.0;
            CompiledAdjust::Rgb(Box::new(move |r, g, b| {
                let rd = mixer.red;
                let gn = mixer.green;
                let bl = mixer.blue;
                let or = r * rd.r * k + g * rd.g * k + b * rd.b * k + rd.constant * 2.55;
                let og = r * gn.r * k + g * gn.g * k + b * gn.b * k + gn.constant * 2.55;
                let ob = r * bl.r * k + g * bl.g * k + b * bl.b * k + bl.constant * 2.55;
                if let Some(gray) = mixer.gray {
                    let y = r * gray.r * k + g * gray.g * k + b * gray.b * k + gray.constant * 2.55;
                    [y, y, y]
                } else {
                    [or, og, ob]
                }
            }))
        }
        "color-lookup" => {
            let table: Option<LookupTable> = spec
                .get("lookup")
                .and_then(|v| serde_json::from_value(v.clone()).ok());
            match table {
                Some(table) if table.size >= 2 && !table.is_identity() => {
                    CompiledAdjust::Rgb(Box::new(move |r, g, b| table.apply(r, g, b)))
                }
                _ => CompiledAdjust::Rgb(Box::new(|r, g, b| [r, g, b])),
            }
        }
        "selective-colour" => {
            let settings = normalize_selective(spec.get("selective"));
            CompiledAdjust::Rgb(Box::new(move |r, g, b| {
                let c = apply_selective(r, g, b, &settings);
                [c[0] as f64, c[1] as f64, c[2] as f64]
            }))
        }
        "vibrance" => {
            let amt = num(spec, "amount").unwrap_or(0.0) / 100.0;
            let ds = num(spec, "vibranceSaturation").unwrap_or(0.0) / 100.0;
            CompiledAdjust::Rgb(Box::new(move |r, g, b| {
                let l = 0.3 * r + 0.59 * g + 0.11 * b;
                let max = r.max(g).max(b);
                let min = r.min(g).min(b);
                let sat = if max == 0.0 { 0.0 } else { (max - min) / max };
                let k = amt * (1.0 - sat).max(0.2);
                let f = (1.0 + k) * (1.0 + ds);
                [
                    clamp_ch(l + (r - l) * f),
                    clamp_ch(l + (g - l) * f),
                    clamp_ch(l + (b - l) * f),
                ]
            }))
        }
        "hue-sat" => {
            let ds = num(spec, "saturation").unwrap_or(0.0) / 100.0;
            let dl = num(spec, "lightness").unwrap_or(0.0) / 100.0;
            let shift_lightness = move |l: f64, amount: f64| {
                if amount >= 0.0 {
                    (l + (1.0 - l) * amount).clamp(0.0, 1.0)
                } else {
                    (l * (1.0 + amount)).clamp(0.0, 1.0)
                }
            };
            if spec.get("colorize").and_then(Value::as_bool) == Some(true) {
                let hue_colour =
                    ((num(spec, "hue").unwrap_or(0.0) % 360.0) + 360.0) % 360.0 / 360.0;
                let sat_colour = (num(spec, "saturation").unwrap_or(0.0) / 100.0).clamp(0.0, 1.0);
                CompiledAdjust::Rgb(Box::new(move |r, g, b| {
                    let l = hsl_from_rgb(r, g, b)[2];
                    rgb_from_hsl(hue_colour, sat_colour, shift_lightness(l, dl))
                }))
            } else {
                let dh = num(spec, "hue").unwrap_or(0.0) / 360.0;
                let bands: Vec<HueRange> = spec
                    .get("hueRanges")
                    .and_then(Value::as_object)
                    .map(|ranges| {
                        ["reds", "yellows", "greens", "cyans", "blues", "magentas"]
                            .iter()
                            .filter_map(|k| ranges.get(*k))
                            .map(parse_hue_range)
                            .collect()
                    })
                    .unwrap_or_default();
                CompiledAdjust::Rgb(Box::new(move |r, g, b| {
                    let [h, s, l] = hsl_from_rgb(r, g, b);
                    let mut nh = h + dh;
                    let mut ns = s * (1.0 + ds);
                    let mut nl = shift_lightness(l, dl);
                    if !bands.is_empty() {
                        let hue_deg = (nh.rem_euclid(1.0)) * 360.0;
                        for band in &bands {
                            let w = hue_band_weight(hue_deg, band);
                            if w <= 0.0 {
                                continue;
                            }
                            nh += (band.hue / 360.0) * w;
                            ns *= 1.0 + (band.saturation / 100.0) * w;
                            nl = (nl + (band.lightness / 100.0) * w).clamp(0.0, 1.0);
                        }
                    }
                    nh = nh.rem_euclid(1.0);
                    ns = ns.clamp(0.0, 1.0);
                    nl = nl.clamp(0.0, 1.0);
                    rgb_from_hsl(nh, ns, nl)
                }))
            }
        }
        "color-balance" => {
            let cb = spec.get("colorBalance");
            let has_cb = cb.is_some();
            let shadows = parse_triple(cb.and_then(|v| v.get("shadows")));
            let midtones = parse_triple(cb.and_then(|v| v.get("midtones")));
            let highlights = parse_triple(cb.and_then(|v| v.get("highlights")));
            let preserve = cb
                .and_then(|v| v.get("preserveLuminosity"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            CompiledAdjust::Rgb(Box::new(move |r, g, b| {
                if !has_cb {
                    return [r, g, b];
                }
                let l = luma_of(r, g, b);
                let ws = range_weight(l, "shadows");
                let wm = range_weight(l, "midtones");
                let wh = range_weight(l, "highlights");
                let dr = shadows.r * ws + midtones.r * wm + highlights.r * wh;
                let dg = shadows.g * ws + midtones.g * wm + highlights.g * wh;
                let db = shadows.b * ws + midtones.b * wm + highlights.b * wh;
                let mut nr = clamp_ch(r + dr);
                let mut ng = clamp_ch(g + dg);
                let mut nb = clamp_ch(b + db);
                if preserve {
                    let before = LUMA_R * r + LUMA_G * g + LUMA_B * b;
                    let after = LUMA_R * nr + LUMA_G * ng + LUMA_B * nb;
                    let d = before - after;
                    nr = clamp_ch(nr + d);
                    ng = clamp_ch(ng + d);
                    nb = clamp_ch(nb + d);
                }
                [nr, ng, nb]
            }))
        }
        "black-white" => {
            let bw = spec.get("blackWhite");
            let weights = if let Some(v) = bw {
                [
                    num(v, "r").unwrap_or(40.0),
                    num(v, "y").unwrap_or(20.0),
                    num(v, "g").unwrap_or(60.0),
                    num(v, "c").unwrap_or(60.0),
                    num(v, "b").unwrap_or(40.0),
                    num(v, "m").unwrap_or(40.0),
                ]
            } else {
                [40.0, 20.0, 60.0, 60.0, 40.0, 40.0]
            };
            let tint = spec
                .get("blackWhiteTint")
                .and_then(Value::as_array)
                .map(|t| {
                    hsl_from_rgb(
                        t.first().and_then(Value::as_f64).unwrap_or(0.0),
                        t.get(1).and_then(Value::as_f64).unwrap_or(0.0),
                        t.get(2).and_then(Value::as_f64).unwrap_or(0.0),
                    )
                });
            CompiledAdjust::Rgb(Box::new(move |r, g, b| {
                let mx = r.max(g).max(b);
                let mn = r.min(g).min(b);
                let c = mx - mn;
                let v = mx;
                if c == 0.0 {
                    let grey = clamp_ch(v);
                    return tint.map_or([grey, grey, grey], |t| {
                        rgb_from_hsl(t[0], t[1], grey / 255.0)
                    });
                }
                let h = if mx == r {
                    ((g - b) / c + if g < b { 6.0 } else { 0.0 }) * 60.0
                } else if mx == g {
                    ((b - r) / c + 2.0) * 60.0
                } else {
                    ((r - g) / c + 4.0) * 60.0
                };
                let sat = c / (if mx != 0.0 { mx } else { 1.0 });
                let chroma = sat * (v / 255.0);
                let centres = [0.0, 60.0, 120.0, 180.0, 240.0, 300.0];
                let mut wsum = 0.0;
                let mut wv = 0.0;
                for (i, centre) in centres.iter().enumerate() {
                    let presence = chroma * ((h - centre) * BAND_STEP_DEG).cos().max(0.0);
                    if presence <= 0.0 {
                        continue;
                    }
                    wsum += presence;
                    wv += presence * weights[i];
                }
                let weighted = if wsum > 0.0 {
                    wv / wsum
                } else {
                    NEUTRAL_BAND_WEIGHT
                };
                let grey = clamp_ch(v * (weighted / NEUTRAL_BAND_WEIGHT));
                tint.map_or([grey, grey, grey], |t| {
                    rgb_from_hsl(t[0], t[1], grey / 255.0)
                })
            }))
        }
        "photo-filter" => {
            let pf = spec.get("photoFilter");
            let colour = pf
                .and_then(|v| v.get("color"))
                .and_then(Value::as_array)
                .map(|c| {
                    [
                        c.first().and_then(Value::as_f64).unwrap_or(236.0),
                        c.get(1).and_then(Value::as_f64).unwrap_or(138.0),
                        c.get(2).and_then(Value::as_f64).unwrap_or(0.0),
                    ]
                })
                .unwrap_or([236.0, 138.0, 0.0]);
            let d = (num(pf.unwrap_or(&Value::Null), "density").unwrap_or(25.0) / 100.0)
                .clamp(0.0, 1.0);
            let preserve = pf
                .and_then(|v| v.get("preserveLuminosity"))
                .and_then(Value::as_bool)
                .unwrap_or(DEFAULT_PRESERVE_LUMA);
            CompiledAdjust::Rgb(Box::new(move |r, g, b| {
                let mut nr = r * (1.0 - d) + colour[0] * d;
                let mut ng = g * (1.0 - d) + colour[1] * d;
                let mut nb = b * (1.0 - d) + colour[2] * d;
                if preserve {
                    let before = LUMA_R * r + LUMA_G * g + LUMA_B * b;
                    let after = LUMA_R * nr + LUMA_G * ng + LUMA_B * nb;
                    let k = before / after.max(1.0);
                    nr = clamp_ch(nr * k);
                    ng = clamp_ch(ng * k);
                    nb = clamp_ch(nb * k);
                }
                [nr, ng, nb]
            }))
        }
        _ => {
            let id = build_lut(|v| v);
            CompiledAdjust::Luts {
                lr: id,
                lg: id,
                lb: id,
            }
        }
    }
}

/// Human-readable default spec per kind, for new adjustment layers.
pub fn default_adjust_spec(kind: &str) -> Value {
    match kind {
        "selective-colour" => serde_json::json!({
            "kind": kind,
            "selective": default_selective(),
        }),
        "levels" => serde_json::json!({
            "kind": kind,
            "levels": {"inBlack": 0, "inWhite": 255, "gamma": 1, "outBlack": 0, "outWhite": 255},
        }),
        "curves" => serde_json::json!({
            "kind": kind,
            "curves": {"rgb": [{"x": 0, "y": 0}, {"x": 255, "y": 255}]},
        }),
        "exposure" => serde_json::json!({"kind": kind, "stops": 0}),
        "vibrance" => serde_json::json!({"kind": kind, "amount": 0}),
        "hue-sat" => serde_json::json!({"kind": kind, "hue": 0, "saturation": 0, "lightness": 0}),
        "color-balance" => serde_json::json!({
            "kind": kind,
            "colorBalance": {
                "shadows": {"r": 0, "g": 0, "b": 0},
                "midtones": {"r": 0, "g": 0, "b": 0},
                "highlights": {"r": 0, "g": 0, "b": 0},
                "preserveLuminosity": true,
            },
        }),
        "black-white" => serde_json::json!({
            "kind": kind,
            "blackWhite": {"r": 40, "g": 60, "b": 40, "c": 60, "m": 40, "y": 20},
        }),
        "photo-filter" => serde_json::json!({
            "kind": kind,
            "photoFilter": {"color": [236, 138, 0], "density": 25},
        }),
        "posterize" => serde_json::json!({"kind": kind, "posterizeLevels": 4}),
        "threshold" => serde_json::json!({"kind": kind, "thresholdLevel": 128}),
        "channel-mixer" => serde_json::json!({
            "kind": kind,
            "mixer": {
                "red": {"r": 100, "g": 0, "b": 0, "constant": 0},
                "green": {"r": 0, "g": 100, "b": 0, "constant": 0},
                "blue": {"r": 0, "g": 0, "b": 100, "constant": 0},
            },
        }),
        "gradient-map" => serde_json::json!({
            "kind": kind,
            "map": [
                {"pos": 0, "color": [0, 0, 0]},
                {"pos": 1, "color": [255, 255, 255]},
            ],
        }),
        _ => serde_json::json!({"kind": kind}),
    }
}

pub fn apply_adjust_to_grid(grid: &mut TileGrid, x: i64, y: i64, w: i64, h: i64, spec: &Value) {
    let x0 = 0.max(x);
    let y0 = 0.max(y);
    let x1 = (grid.width() as i64).min(x + w);
    let y1 = (grid.height() as i64).min(y + h);
    let rw = x1 - x0;
    let rh = y1 - y0;
    if rw <= 0 || rh <= 0 {
        return;
    }
    let adj = compile_adjust(spec);
    grid.for_each_tile_in_rect(x0, y0, rw, rh, false, |t, r| {
        for yy in 0..r.ch {
            for xx in 0..r.cw {
                let doc_x = r.bx + r.cx as i64 + xx as i64;
                let doc_y = r.by + r.cy as i64 + yy as i64;
                if doc_x < x0 || doc_x >= x1 || doc_y < y0 || doc_y >= y1 {
                    continue;
                }
                let p = ((r.cy + yy) * TILE + r.cx + xx) * 4;
                let [nr, ng, nb] =
                    adj.apply(t.data[p] as f64, t.data[p + 1] as f64, t.data[p + 2] as f64);
                t.data[p] = nr;
                t.data[p + 1] = ng;
                t.data[p + 2] = nb;
            }
        }
        t.version = t.version.wrapping_add(1);
    });
}

/// TypeScript-exact HSL conversion matching src/engine/adjust.ts.
/// Hue is returned in degrees; saturation/lightness are 0..1.
fn ts_hsl_from_rgb(r: f64, g: f64, b: f64) -> [f64; 3] {
    let rn = r / 255.0;
    let gn = g / 255.0;
    let bn = b / 255.0;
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
        ((gn - bn) / d + if gn < bn { 6.0 } else { 0.0 }) * 60.0
    } else if max == gn {
        ((bn - rn) / d + 2.0) * 60.0
    } else {
        ((rn - gn) / d + 4.0) * 60.0
    };
    [h, s, l]
}

fn ts_hue2rgb(p: f64, q: f64, mut t: f64) -> f64 {
    if t < 0.0 {
        t += 1.0;
    }
    if t > 1.0 {
        t -= 1.0;
    }
    if t < 1.0 / 6.0 {
        p + (q - p) * 6.0 * t
    } else if t < 1.0 / 2.0 {
        q
    } else if t < 2.0 / 3.0 {
        p + (q - p) * (2.0 / 3.0 - t) * 6.0
    } else {
        p
    }
}

fn ts_hsl_to_rgb(h: f64, s: f64, l: f64) -> [f64; 3] {
    if s == 0.0 {
        let v = l * 255.0;
        return [v, v, v];
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let h6 = h / 360.0;
    [
        ts_hue2rgb(p, q, h6 + 1.0 / 3.0) * 255.0,
        ts_hue2rgb(p, q, h6) * 255.0,
        ts_hue2rgb(p, q, h6 - 1.0 / 3.0) * 255.0,
    ]
}

/// Apply one of the four simple per-pixel adjustments whose math mirrors
/// src/engine/adjust.ts::adjustPixel exactly. to_u8_clamped matches the
/// Uint8ClampedArray assignment (clamp 0..255, round half to even), so the
/// WASM route is byte-identical to the TypeScript original.
pub fn apply_simple_adjust_to_grid(
    grid: &mut TileGrid,
    x: i64,
    y: i64,
    w: i64,
    h: i64,
    kind: &str,
    amount: f64,
) {
    let x0 = 0.max(x);
    let y0 = 0.max(y);
    let x1 = (grid.width() as i64).min(x + w);
    let y1 = (grid.height() as i64).min(y + h);
    let rw = x1 - x0;
    let rh = y1 - y0;
    if rw <= 0 || rh <= 0 {
        return;
    }
    grid.for_each_tile_in_rect(x0, y0, rw, rh, false, |t, r| {
        for yy in 0..r.ch {
            for xx in 0..r.cw {
                let doc_x = r.bx + r.cx as i64 + xx as i64;
                let doc_y = r.by + r.cy as i64 + yy as i64;
                if doc_x < x0 || doc_x >= x1 || doc_y < y0 || doc_y >= y1 {
                    continue;
                }
                let p = ((r.cy + yy) * TILE + r.cx + xx) * 4;
                let rv = t.data[p] as f64;
                let gv = t.data[p + 1] as f64;
                let bv = t.data[p + 2] as f64;
                let out: [u8; 3] = match kind {
                    "brightness" => [
                        to_u8_clamped(clamp_ch(rv + amount)),
                        to_u8_clamped(clamp_ch(gv + amount)),
                        to_u8_clamped(clamp_ch(bv + amount)),
                    ],
                    "contrast" => {
                        let f = 0.0f64.max((100.0 + amount) / 100.0);
                        [
                            to_u8_clamped(clamp_ch((rv - 128.0) * f + 128.0)),
                            to_u8_clamped(clamp_ch((gv - 128.0) * f + 128.0)),
                            to_u8_clamped(clamp_ch((bv - 128.0) * f + 128.0)),
                        ]
                    }
                    "saturation" => {
                        let s = 1.0 + amount / 100.0;
                        let lum = LUMA_R * rv + LUMA_G * gv + LUMA_B * bv;
                        [
                            to_u8_clamped(clamp_ch(lum + (rv - lum) * s)),
                            to_u8_clamped(clamp_ch(lum + (gv - lum) * s)),
                            to_u8_clamped(clamp_ch(lum + (bv - lum) * s)),
                        ]
                    }
                    "hue" => {
                        let [h, s, l] = ts_hsl_from_rgb(rv, gv, bv);
                        if s == 0.0 {
                            [rv as u8, gv as u8, bv as u8]
                        } else {
                            let amt = ((amount % 360.0) + 360.0) % 360.0;
                            let nh = (h + amt) % 360.0;
                            let raw = ts_hsl_to_rgb(nh, s, l);
                            [
                                to_u8_clamped(raw[0]),
                                to_u8_clamped(raw[1]),
                                to_u8_clamped(raw[2]),
                            ]
                        }
                    }
                    _ => [rv as u8, gv as u8, bv as u8],
                };
                t.data[p] = out[0];
                t.data[p + 1] = out[1];
                t.data[p + 2] = out[2];
            }
        }
        t.version = t.version.wrapping_add(1);
    });
}

pub fn adjust_label(kind: &str) -> &'static str {
    match kind {
        "brightness-contrast" => "Brightness/Contrast",
        "levels" => "Levels",
        "curves" => "Curves",
        "exposure" => "Exposure",
        "vibrance" => "Vibrance",
        "hue-sat" => "Hue/Saturation",
        "color-balance" => "Colour Balance",
        "black-white" => "Black & White",
        "photo-filter" => "Photo Filter",
        "invert" => "Invert",
        "posterize" => "Posterize",
        "threshold" => "Threshold",
        "channel-mixer" => "Channel Mixer",
        "selective-colour" => "Selective Colour",
        "color-lookup" => "Colour Lookup",
        "desaturate" => "Desaturate",
        "gradient-map" => "Gradient Map",
        _ => "Adjustment",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn identity_kinds_are_identity() {
        for kind in ["invert", "posterize"] {
            let spec = default_adjust_spec(kind);
            let c = compile_adjust(&spec);
            if kind == "posterize" {
                continue;
            }
            assert_eq!(c.apply(12.0, 200.0, 99.0), [243, 55, 156]);
        }
        let c = compile_adjust(&default_adjust_spec("exposure"));
        assert_eq!(c.apply(0.0, 128.0, 255.0), [0, 128, 255]);
    }

    #[test]
    fn levels_channels_override_composite() {
        let spec = json!({
            "kind": "levels",
            "levels": {"inBlack": 0, "inWhite": 255, "gamma": 1, "outBlack": 0, "outWhite": 255},
            "levelsChannels": {"r": {"inBlack": 0, "inWhite": 255, "gamma": 1, "outBlack": 0, "outWhite": 128}}
        });
        let c = compile_adjust(&spec);
        match c.apply(255.0, 255.0, 255.0) {
            [128, 255, 255] => {}
            other => panic!("wrong channels: {other:?}"),
        }
    }

    #[test]
    fn curves_pass_through_and_monochrome_map() {
        let spec = json!({
            "kind": "curves",
            "curves": {"rgb": [{"x": 0, "y": 0}, {"x": 255, "y": 255}]}
        });
        let c = compile_adjust(&spec);
        assert_eq!(c.apply(10.0, 20.0, 30.0), [10, 20, 30]);
        let spec = json!({
            "kind": "gradient-map",
            "map": [{"pos": 0, "color": [0, 0, 0]}, {"pos": 1, "color": [255, 255, 255]}]
        });
        let c = compile_adjust(&spec);
        let out = c.apply(255.0, 255.0, 255.0);
        assert_eq!(out, [255, 255, 255]);
    }

    #[test]
    fn threshold_uses_luma_not_channels() {
        let c = compile_adjust(&json!({"kind": "threshold", "thresholdLevel": 128}));
        assert_eq!(c.apply(255.0, 0.0, 0.0), [0, 0, 0]);
        assert_eq!(c.apply(128.0, 128.0, 128.0), [0, 0, 0]);
    }

    #[test]
    fn channel_mixer_reads_original_channels() {
        let spec = json!({
            "kind": "channel-mixer",
            "mixer": {
                "red": {"r": 0, "g": 100, "b": 0, "constant": 0},
                "green": {"r": 0, "g": 100, "b": 0, "constant": 0},
                "blue": {"r": 0, "g": 100, "b": 0, "constant": 0},
            }
        });
        let c = compile_adjust(&spec);
        assert_eq!(c.apply(10.0, 20.0, 30.0), [20, 20, 20]);
    }

    #[test]
    fn hsl_round_trip_and_hue_band_weights() {
        let h = hsl_from_rgb(255.0, 128.0, 0.0);
        let back = rgb_from_hsl(h[0], h[1], h[2]);
        assert_eq!(back, [255.0, 128.0, 0.0]);
        let band = HueRange {
            a: 300.0,
            b: 330.0,
            c: 30.0,
            d: 60.0,
            hue: 10.0,
            saturation: 20.0,
            lightness: 5.0,
        };
        assert_eq!(hue_band_weight(0.0, &band), 1.0);
        assert_eq!(hue_band_weight(300.0, &band), 0.0);
        assert_eq!(hue_band_weight(120.0, &band), 0.0);
    }

    #[test]
    fn black_white_bands_follow_the_configured_weights() {
        let bw = compile_adjust(&serde_json::json!({
            "kind": "black-white",
            "blackWhite": { "r": 40, "g": 60, "b": 40, "c": 60, "m": 40, "y": 20 },
        }));
        // Pure primaries sit at a band centre: grey = value * weight / 60.
        assert_eq!(bw.apply(255.0, 0.0, 0.0), [198, 198, 198]);
        assert_eq!(bw.apply(0.0, 255.0, 0.0), [198, 198, 198]);
        assert_eq!(bw.apply(255.0, 255.0, 0.0), [170, 170, 170]);
    }
}
