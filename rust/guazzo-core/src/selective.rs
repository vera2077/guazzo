//! Photoshop's Selective Colour as a per-pixel recipe.
//!
//! Nine ranges (six hue, three tone) with CMYK offsets in percent. The
//! arithmetic happens in CMYK so the four sliders do not interfere.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SelectiveRange {
    Reds,
    Yellows,
    Greens,
    Cyans,
    Blues,
    Magentas,
    Whites,
    Neutrals,
    Blacks,
}

pub const SELECTIVE_RANGES: [SelectiveRange; 9] = [
    SelectiveRange::Reds,
    SelectiveRange::Yellows,
    SelectiveRange::Greens,
    SelectiveRange::Cyans,
    SelectiveRange::Blues,
    SelectiveRange::Magentas,
    SelectiveRange::Whites,
    SelectiveRange::Neutrals,
    SelectiveRange::Blacks,
];

impl SelectiveRange {
    pub fn index(self) -> usize {
        match self {
            SelectiveRange::Reds => 0,
            SelectiveRange::Yellows => 1,
            SelectiveRange::Greens => 2,
            SelectiveRange::Cyans => 3,
            SelectiveRange::Blues => 4,
            SelectiveRange::Magentas => 5,
            SelectiveRange::Whites => 6,
            SelectiveRange::Neutrals => 7,
            SelectiveRange::Blacks => 8,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SelectiveRange::Reds => "Reds",
            SelectiveRange::Yellows => "Yellows",
            SelectiveRange::Greens => "Greens",
            SelectiveRange::Cyans => "Cyans",
            SelectiveRange::Blues => "Blues",
            SelectiveRange::Magentas => "Magentas",
            SelectiveRange::Whites => "Whites",
            SelectiveRange::Neutrals => "Neutrals",
            SelectiveRange::Blacks => "Blacks",
        }
    }

    fn hue_centre(self) -> Option<f64> {
        Some(match self {
            SelectiveRange::Reds => 0.0,
            SelectiveRange::Yellows => 60.0,
            SelectiveRange::Greens => 120.0,
            SelectiveRange::Cyans => 180.0,
            SelectiveRange::Blues => 240.0,
            SelectiveRange::Magentas => 300.0,
            _ => return None,
        })
    }
}

/// Offsets in percent, -100..100: `[cyan, magenta, yellow, black]`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct CmykOffsets {
    pub c: f64,
    pub m: f64,
    pub y: f64,
    pub k: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SelectiveSettings {
    pub mode: SelectiveMode,
    pub ranges: [CmykOffsets; 9],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SelectiveMode {
    Relative,
    Absolute,
}

pub fn default_selective() -> SelectiveSettings {
    SelectiveSettings {
        mode: SelectiveMode::Relative,
        ranges: [CmykOffsets::default(); 9],
    }
}

fn num(v: Option<&serde_json::Value>, fallback: f64) -> f64 {
    match v {
        Some(serde_json::Value::Number(n)) => {
            n.as_f64().filter(|v| v.is_finite()).unwrap_or(fallback)
        }
        _ => fallback,
    }
}

fn clamp_percent(v: f64) -> f64 {
    ((v * 10.0).round() / 10.0).clamp(-100.0, 100.0)
}

/// Sanitises a stored recipe; unreadable ranges fall back to zero.
pub fn normalize_selective(input: Option<&serde_json::Value>) -> SelectiveSettings {
    let Some(serde_json::Value::Object(raw)) = input else {
        return default_selective();
    };
    let mut out = default_selective();
    out.mode = if raw.get("mode").and_then(|v| v.as_str()) == Some("absolute") {
        SelectiveMode::Absolute
    } else {
        SelectiveMode::Relative
    };
    if let Some(serde_json::Value::Object(ranges)) = raw.get("ranges") {
        for range in SELECTIVE_RANGES {
            let key = serde_json::to_value(range)
                .ok()
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_default();
            let Some(serde_json::Value::Object(entry)) = ranges.get(&key) else {
                continue;
            };
            out.ranges[range.index()] = CmykOffsets {
                c: clamp_percent(num(entry.get("c"), 0.0)),
                m: clamp_percent(num(entry.get("m"), 0.0)),
                y: clamp_percent(num(entry.get("y"), 0.0)),
                k: clamp_percent(num(entry.get("k"), 0.0)),
            };
        }
    }
    out
}

pub fn selective_is_identity(settings: &SelectiveSettings) -> bool {
    settings
        .ranges
        .iter()
        .all(|v| v.c == 0.0 && v.m == 0.0 && v.y == 0.0 && v.k == 0.0)
}

fn hue_of(r: f64, g: f64, b: f64, max: f64, min: f64) -> f64 {
    let d = max - min;
    if d <= 0.0 {
        return 0.0;
    }
    let mut h = if max == r {
        ((g - b) / d) % 6.0
    } else if max == g {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h *= 60.0;
    if h < 0.0 {
        h + 360.0
    } else {
        h
    }
}

fn circular_distance(a: f64, b: f64) -> f64 {
    let d = (a - b).abs() % 360.0;
    if d > 180.0 {
        360.0 - d
    } else {
        d
    }
}

/// How much each of the nine ranges owns this pixel.
pub fn selective_weights(r: f64, g: f64, b: f64) -> [f64; 9] {
    let rn = r / 255.0;
    let gn = g / 255.0;
    let bn = b / 255.0;
    let max = rn.max(gn).max(bn);
    let min = rn.min(gn).min(bn);
    let luma = 0.3 * rn + 0.59 * gn + 0.11 * bn;
    let sat = if max > 0.0 { (max - min) / max } else { 0.0 };
    let hue = hue_of(rn, gn, bn, max, min);
    let colour_weight = (sat * 2.0).min(1.0);
    let mut w = [0.0f64; 9];
    for range in SELECTIVE_RANGES {
        if let Some(centre) = range.hue_centre() {
            let d = circular_distance(hue, centre);
            w[range.index()] = if d >= 60.0 {
                0.0
            } else {
                (1.0 - d / 60.0) * colour_weight
            };
        }
    }
    let grey = 1.0 - sat;
    w[SelectiveRange::Whites.index()] = grey * ((luma - 0.55) / 0.45).clamp(0.0, 1.0);
    w[SelectiveRange::Blacks.index()] = grey * ((0.45 - luma) / 0.45).clamp(0.0, 1.0);
    w[SelectiveRange::Neutrals.index()] = grey * (1.0 - (2.0 * luma - 1.0).abs()).max(0.0);
    w
}

fn rgb_to_cmyk(r: f64, g: f64, b: f64) -> [f64; 4] {
    let k = 1.0 - r.max(g).max(b);
    if k >= 1.0 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let d = 1.0 - k;
    [(1.0 - r - k) / d, (1.0 - g - k) / d, (1.0 - b - k) / d, k]
}

/// Applies the recipe to one pixel; returns 0..255 channels.
pub fn apply_selective(r: f64, g: f64, b: f64, settings: &SelectiveSettings) -> [u8; 3] {
    if selective_is_identity(settings) {
        return [r as u8, g as u8, b as u8];
    }
    let w = selective_weights(r, g, b);
    let mut cmyk = rgb_to_cmyk(r / 255.0, g / 255.0, b / 255.0);
    let absolute = settings.mode == SelectiveMode::Absolute;
    for range in SELECTIVE_RANGES {
        let adj = settings.ranges[range.index()];
        let weight = w[range.index()];
        if weight <= 0.0 || (adj.c == 0.0 && adj.m == 0.0 && adj.y == 0.0 && adj.k == 0.0) {
            continue;
        }
        let amount = [adj.c / 100.0, adj.m / 100.0, adj.y / 100.0, adj.k / 100.0];
        for i in 0..4 {
            let pct = amount[i];
            if pct == 0.0 {
                continue;
            }
            let here = cmyk[i];
            let step = if absolute { pct } else { here * pct };
            cmyk[i] = (here + weight * step).clamp(0.0, 1.0);
        }
    }
    let kk = cmyk[3];
    let ch = |c: f64| ((1.0 - c) * (1.0 - kk) * 255.0).round().clamp(0.0, 255.0) as u8;
    [ch(cmyk[0]), ch(cmyk[1]), ch(cmyk[2])]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn settings(ranges: serde_json::Value, mode: &str) -> SelectiveSettings {
        normalize_selective(Some(&json!({"mode": mode, "ranges": ranges})))
    }

    #[test]
    fn identity_is_fast_and_exact() {
        let s = settings(json!({}), "relative");
        assert!(selective_is_identity(&s));
        assert_eq!(apply_selective(12.0, 200.0, 99.0, &s), [12, 200, 99]);
    }

    #[test]
    fn normalises_and_clamps_offsets() {
        let s = settings(
            json!({"reds": {"c": 12.345, "m": -200, "y": 7, "k": 1}}),
            "absolute",
        );
        assert_eq!(s.mode, SelectiveMode::Absolute);
        assert_eq!(
            s.ranges[0],
            CmykOffsets {
                c: 12.3,
                m: -100.0,
                y: 7.0,
                k: 1.0
            }
        );
        let junk = normalize_selective(Some(&json!(42)));
        assert!(selective_is_identity(&junk));
    }

    #[test]
    fn hue_windows_are_triangular_and_sum_to_colour_weight() {
        for hue in [0.0, 60.0, 120.0, 180.0, 240.0, 300.0] {
            let [r, g, b] = hsl_to_rgb(hue, 1.0, 0.5);
            let w = selective_weights(r, g, b);
            let chromatic: f64 = w[..6].iter().sum();
            assert!((chromatic - 1.0).abs() < 1e-9, "hue {hue} -> {chromatic}");
        }
    }

    #[test]
    fn relative_and_absolute_differ_as_documented() {
        let rel = settings(json!({"blues": {"c": 10}}), "relative");
        let abs = settings(json!({"blues": {"c": 10}}), "absolute");
        let (r, g, b) = (30.0, 90.0, 220.0);
        let a = apply_selective(r, g, b, &rel);
        let b2 = apply_selective(r, g, b, &abs);
        assert_ne!(a, b2);
        assert_ne!(a, [30, 90, 220]);
    }

    #[test]
    fn zero_weight_ranges_do_not_change_pixels() {
        let s = settings(
            json!({"reds": {"c": 100, "m": 100, "y": 100, "k": 100}}),
            "absolute",
        );
        assert_eq!(apply_selective(0.0, 0.0, 255.0, &s), [0, 0, 255]);
    }

    fn hsl_to_rgb(h: f64, s: f64, l: f64) -> [f64; 3] {
        let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
        let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
        let m = l - c / 2.0;
        let (r, g, b) = match h {
            _ if h < 60.0 => (c, x, 0.0),
            _ if h < 120.0 => (x, c, 0.0),
            _ if h < 180.0 => (0.0, c, x),
            _ if h < 240.0 => (0.0, x, c),
            _ if h < 300.0 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        [(r + m) * 255.0, (g + m) * 255.0, (b + m) * 255.0]
    }
}
