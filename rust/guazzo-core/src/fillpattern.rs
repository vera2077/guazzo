//! Procedurally generated pattern fills.
//!
//! Nothing is vendored: every pixel asks which cell it is in, so the fill stays
//! live at any canvas size.

use serde::{Deserialize, Serialize};

use crate::fillgradient::FillRgb;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FillPatternKind {
    Checker,
    Stripes,
    Dots,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FillPattern {
    pub kind: FillPatternKind,
    pub size: i64,
    pub color_a: FillRgb,
    pub color_b: FillRgb,
}

const MIN_SIZE: i64 = 2;
const MAX_SIZE: i64 = 256;

pub fn default_fill_pattern() -> FillPattern {
    FillPattern {
        kind: FillPatternKind::Checker,
        size: 32,
        color_a: [255, 255, 255],
        color_b: [120, 120, 120],
    }
}

fn clamp_size(value: Option<&serde_json::Value>) -> i64 {
    let n = match value {
        Some(serde_json::Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        _ => f64::NAN,
    };
    if n.is_finite() {
        (n.round() as i64).clamp(MIN_SIZE, MAX_SIZE)
    } else {
        default_fill_pattern().size
    }
}

fn pattern_channel(value: Option<&serde_json::Value>, fallback: u8) -> u8 {
    let n = match value {
        Some(serde_json::Value::Number(n)) => n.as_f64().unwrap_or(f64::NAN),
        _ => f64::NAN,
    };
    if n.is_finite() {
        (n.round() as i64).clamp(0, 255) as u8
    } else {
        fallback
    }
}

fn pattern_color(value: Option<&serde_json::Value>, fallback: FillRgb) -> FillRgb {
    let Some(serde_json::Value::Array(arr)) = value else {
        return fallback;
    };
    if arr.len() < 3 {
        return fallback;
    }
    [
        pattern_channel(arr.first(), fallback[0]),
        pattern_channel(arr.get(1), fallback[1]),
        pattern_channel(arr.get(2), fallback[2]),
    ]
}

/// Sanitiser for project load, the dialog and anything else untrusted.
pub fn normalize_fill_pattern(input: Option<&serde_json::Value>) -> FillPattern {
    let Some(serde_json::Value::Object(raw)) = input else {
        return default_fill_pattern();
    };
    let kind = match raw.get("kind").and_then(|v| v.as_str()) {
        Some("checker") => FillPatternKind::Checker,
        Some("stripes") => FillPatternKind::Stripes,
        Some("dots") => FillPatternKind::Dots,
        _ => FillPatternKind::Checker,
    };
    FillPattern {
        kind,
        size: clamp_size(raw.get("size")),
        color_a: pattern_color(raw.get("colorA"), default_fill_pattern().color_a),
        color_b: pattern_color(raw.get("colorB"), default_fill_pattern().color_b),
    }
}

/// The colour of the pattern at an integer document pixel.
pub fn fill_pattern_colour_at(pattern: &FillPattern, gx: i64, gy: i64) -> FillRgb {
    let size = pattern.size.max(MIN_SIZE);
    let cx = gx.div_euclid(size);
    let cy = gy.div_euclid(size);
    match pattern.kind {
        FillPatternKind::Stripes => {
            let stripe = (gx + gy).div_euclid(size);
            if stripe & 1 == 0 {
                pattern.color_a
            } else {
                pattern.color_b
            }
        }
        FillPatternKind::Dots => {
            let half = size as f64 / 2.0;
            let dx = (gx.rem_euclid(size)) as f64 - half + 0.5;
            let dy = (gy.rem_euclid(size)) as f64 - half + 0.5;
            if dx * dx + dy * dy <= half * half * 0.62 {
                pattern.color_a
            } else {
                pattern.color_b
            }
        }
        FillPatternKind::Checker => {
            if (cx + cy) & 1 == 0 {
                pattern.color_a
            } else {
                pattern.color_b
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn p(kind: &str, size: i64, a: [u8; 3], b: [u8; 3]) -> FillPattern {
        FillPattern {
            kind: match kind {
                "stripes" => FillPatternKind::Stripes,
                "dots" => FillPatternKind::Dots,
                _ => FillPatternKind::Checker,
            },
            size,
            color_a: a,
            color_b: b,
        }
    }

    #[test]
    fn checker_alternates_every_tile() {
        let pat = p("checker", 16, [255, 0, 0], [0, 0, 255]);
        assert_eq!(fill_pattern_colour_at(&pat, 0, 0), [255, 0, 0]);
        assert_eq!(fill_pattern_colour_at(&pat, 16, 0), [0, 0, 255]);
        assert_eq!(fill_pattern_colour_at(&pat, 0, 16), [0, 0, 255]);
        assert_eq!(fill_pattern_colour_at(&pat, 16, 16), [255, 0, 0]);
    }

    #[test]
    fn stripes_run_diagonally() {
        let pat = p("stripes", 8, [255, 0, 0], [0, 0, 255]);
        assert_eq!(fill_pattern_colour_at(&pat, 0, 0), [255, 0, 0]);
        assert_eq!(fill_pattern_colour_at(&pat, 4, 4), [0, 0, 255]);
        assert_eq!(fill_pattern_colour_at(&pat, 8, 8), [255, 0, 0]);
    }

    #[test]
    fn dots_sit_at_cell_centres() {
        let pat = p("dots", 16, [255, 0, 0], [0, 0, 255]);
        assert_eq!(fill_pattern_colour_at(&pat, 8, 8), [255, 0, 0]);
        assert_eq!(fill_pattern_colour_at(&pat, 0, 0), [0, 0, 255]);
    }

    #[test]
    fn sanitiser_clamps_and_rejects_junk() {
        let pat = normalize_fill_pattern(Some(&json!({
            "kind":"dots","size":9999,"colorA":[300,-4,7.6],"colorB":"x"
        })));
        assert_eq!(pat.kind, FillPatternKind::Dots);
        assert_eq!(pat.size, 256);
        assert_eq!(pat.color_a, [255, 0, 8]);
        assert_eq!(pat.color_b, default_fill_pattern().color_b);
        let fallback = normalize_fill_pattern(None);
        assert_eq!(fallback.kind, FillPatternKind::Checker);
    }
}
