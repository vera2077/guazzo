//! Sampling maths for a live **gradient fill layer**.
//!
//! Evaluated per document pixel at composite time, so it survives canvas
//! resizes and re-edits.

use serde::{Deserialize, Serialize};

pub type FillRgb = [u8; 3];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FillGradientStop {
    pub at: f64,
    pub color: FillRgb,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FillGradientType {
    Linear,
    Radial,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FillGradientSpec {
    #[serde(rename = "type")]
    pub kind: FillGradientType,
    pub angle: f64,
    pub stops: Vec<FillGradientStop>,
}

pub const MAX_GRADIENT_STOPS: usize = 64;

pub fn default_fill_gradient() -> FillGradientSpec {
    FillGradientSpec {
        kind: FillGradientType::Linear,
        angle: 90.0,
        stops: vec![
            FillGradientStop {
                at: 0.0,
                color: [255, 255, 255],
            },
            FillGradientStop {
                at: 1.0,
                color: [0, 0, 0],
            },
        ],
    }
}

fn clamp_fill_unit(v: f64) -> f64 {
    v.clamp(0.0, 1.0)
}

fn fill_channel(v: f64) -> u8 {
    if v.is_finite() {
        v.round().clamp(0.0, 255.0) as u8
    } else {
        0
    }
}

fn js_number(v: Option<&serde_json::Value>) -> f64 {
    let Some(v) = v else { return f64::NAN };
    match v {
        serde_json::Value::Number(n) => n.as_f64().unwrap_or(f64::NAN),
        serde_json::Value::String(s) => s.trim().parse::<f64>().unwrap_or(f64::NAN),
        serde_json::Value::Bool(b) => {
            if *b {
                1.0
            } else {
                0.0
            }
        }
        serde_json::Value::Null => 0.0,
        _ => f64::NAN,
    }
}

/// Sanitiser for project load, the dialog and anything else untrusted.
pub fn normalize_fill_gradient(input: Option<&serde_json::Value>) -> FillGradientSpec {
    let Some(serde_json::Value::Object(raw)) = input else {
        return default_fill_gradient();
    };
    let mut stops: Vec<FillGradientStop> = Vec::new();
    if let Some(serde_json::Value::Array(list)) = raw.get("stops") {
        for s in list.iter().take(MAX_GRADIENT_STOPS) {
            let Some(obj) = s.as_object() else { continue };
            let Some(serde_json::Value::Array(color)) = obj.get("color") else {
                continue;
            };
            if color.len() < 3 {
                continue;
            }
            let at = clamp_fill_unit(js_number(obj.get("at")));
            stops.push(FillGradientStop {
                at: if at.is_finite() { at } else { 0.0 },
                color: [
                    fill_channel(js_number(color.first())),
                    fill_channel(js_number(color.get(1))),
                    fill_channel(js_number(color.get(2))),
                ],
            });
        }
    }
    stops.sort_by(|a, b| a.at.total_cmp(&b.at));
    let stops = if stops.len() >= 2 {
        stops
    } else {
        default_fill_gradient().stops
    };
    let angle = js_number(raw.get("angle"));
    FillGradientSpec {
        kind: if raw.get("type").and_then(|v| v.as_str()) == Some("radial") {
            FillGradientType::Radial
        } else {
            FillGradientType::Linear
        },
        angle: if angle.is_finite() { angle } else { 90.0 },
        stops,
    }
}

/// Where along the gradient (0..1) a document pixel sits.
pub fn fill_gradient_param(
    gradient: &FillGradientSpec,
    gx: f64,
    gy: f64,
    width: f64,
    height: f64,
) -> f64 {
    let w = 1.0f64.max(width - 1.0);
    let h = 1.0f64.max(height - 1.0);
    if gradient.kind == FillGradientType::Radial {
        let cx = w / 2.0;
        let cy = h / 2.0;
        let max = cx.hypot(cy);
        let max = if max == 0.0 { 1.0 } else { max };
        return clamp_fill_unit((gx - cx).hypot(gy - cy) / max);
    }
    let rad = (gradient.angle * std::f64::consts::PI) / 180.0;
    let dx = rad.cos();
    let dy = rad.sin();
    let span = dx.abs() + dy.abs();
    let span = if span == 0.0 { 1.0 } else { span };
    let offset = (gx / w - 0.5) * dx + (gy / h - 0.5) * dy;
    clamp_fill_unit(offset / span + 0.5)
}

/// The gradient's colour at one document pixel.
pub fn fill_gradient_colour_at(
    gradient: &FillGradientSpec,
    gx: f64,
    gy: f64,
    width: f64,
    height: f64,
) -> FillRgb {
    let t = fill_gradient_param(gradient, gx, gy, width, height);
    let Some(first) = gradient.stops.first() else {
        return [0, 0, 0];
    };
    if t <= first.at {
        return first.color;
    }
    let Some(last) = gradient.stops.last() else {
        return [0, 0, 0];
    };
    if t >= last.at {
        return last.color;
    }
    for pair in gradient.stops.windows(2) {
        let a = &pair[0];
        let b = &pair[1];
        if t > b.at {
            continue;
        }
        let span = b.at - a.at;
        let k = if span <= 0.0 { 0.0 } else { (t - a.at) / span };
        let mix = |x: u8, y: u8| -> u8 {
            (x as f64 + (y as f64 - x as f64) * k)
                .round()
                .clamp(0.0, 255.0) as u8
        };
        return [
            mix(a.color[0], b.color[0]),
            mix(a.color[1], b.color[1]),
            mix(a.color[2], b.color[2]),
        ];
    }
    last.color
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const RED: FillRgb = [255, 0, 0];
    const BLUE: FillRgb = [0, 0, 255];

    fn spec(stops: serde_json::Value, angle: f64, kind: &str) -> FillGradientSpec {
        normalize_fill_gradient(Some(&json!({
            "type": kind, "angle": angle, "stops": stops
        })))
    }

    fn rgba(stops: serde_json::Value) -> FillGradientSpec {
        spec(stops, 0.0, "linear")
    }

    #[test]
    fn sorts_stops_and_keeps_endpoints() {
        let g = rgba(json!([{"at":1,"color":BLUE},{"at":0,"color":RED}]));
        assert_eq!(g.stops.len(), 2);
        assert_eq!(g.stops[0].at, 0.0);
        assert_eq!(g.stops[1].at, 1.0);
    }

    #[test]
    fn clamps_channels_and_drops_malformed_stops() {
        let g = spec(
            json!([
                {"at":0,"color":[300,-20,12.6]},
                {"at":0.5,"color":[-1,-1]},
                {"at":1,"color":[0,0,255]}
            ]),
            0.0,
            "radial",
        );
        assert_eq!(g.stops.len(), 2);
        assert_eq!(g.stops[0].color, [255, 0, 13]);
    }

    #[test]
    fn falls_back_to_default_below_two_stops() {
        let g = rgba(json!([{"at":0.5,"color":RED}]));
        assert_eq!(g.stops, default_fill_gradient().stops);
        assert_eq!(g.kind, FillGradientType::Linear);
    }

    #[test]
    fn survives_nonsense_input() {
        for input in [
            None,
            Some(json!(null)),
            Some(json!(42)),
            Some(json!("x")),
            Some(json!({})),
        ] {
            let g = normalize_fill_gradient(input.as_ref());
            assert_eq!(g.stops.len(), 2);
            assert_eq!(g.kind, FillGradientType::Linear);
        }
    }

    #[test]
    fn linear_runs_end_to_end_and_stays_in_range() {
        let g = rgba(json!([{"at":0,"color":RED},{"at":1,"color":BLUE}]));
        assert_eq!(fill_gradient_param(&g, 0.0, 50.0, 100.0, 100.0), 0.0);
        assert_eq!(fill_gradient_param(&g, 99.0, 50.0, 100.0, 100.0), 1.0);
        for x in 0..100 {
            let t = fill_gradient_param(&g, x as f64, 50.0, 100.0, 100.0);
            assert!((0.0..=1.0).contains(&t));
        }
        let mid = fill_gradient_colour_at(&g, 50.0, 50.0, 100.0, 100.0);
        assert!(mid[0] > 0 && mid[0] < 255);
        assert!(mid[2] > 0 && mid[2] < 255);
    }

    #[test]
    fn radial_is_a_disc() {
        let g = spec(
            json!([{"at":0,"color":RED},{"at":1,"color":BLUE}]),
            0.0,
            "radial",
        );
        let left = fill_gradient_param(&g, 0.0, 50.0, 101.0, 101.0);
        assert_eq!(left, fill_gradient_param(&g, 100.0, 50.0, 101.0, 101.0));
        assert_eq!(left, fill_gradient_param(&g, 50.0, 0.0, 101.0, 101.0));
        assert_eq!(fill_gradient_param(&g, 50.0, 50.0, 101.0, 101.0), 0.0);
        let centre = fill_gradient_colour_at(&g, 50.0, 50.0, 101.0, 101.0);
        assert_eq!(centre, [255, 0, 0]);
        assert!(fill_gradient_param(&g, 0.0, 0.0, 101.0, 101.0) > left);
    }

    #[test]
    fn angle_controls_the_axis() {
        let h = spec(
            json!([{"at":0,"color":RED},{"at":1,"color":BLUE}]),
            0.0,
            "linear",
        );
        let v = spec(
            json!([{"at":0,"color":RED},{"at":1,"color":BLUE}]),
            90.0,
            "linear",
        );
        assert_eq!(
            fill_gradient_param(&h, 0.0, 10.0, 100.0, 100.0),
            fill_gradient_param(&h, 0.0, 90.0, 100.0, 100.0)
        );
        assert!(
            fill_gradient_param(&v, 50.0, 0.0, 100.0, 100.0)
                < fill_gradient_param(&v, 50.0, 99.0, 100.0, 100.0)
        );
    }

    #[test]
    fn holds_end_colours_outside_their_stops() {
        let g = rgba(json!([{"at":0.25,"color":RED},{"at":0.75,"color":BLUE}]));
        assert_eq!(fill_gradient_colour_at(&g, 0.0, 50.0, 100.0, 100.0), RED);
        assert_eq!(fill_gradient_colour_at(&g, 99.0, 50.0, 100.0, 100.0), BLUE);
    }

    #[test]
    fn middle_stop_is_exact() {
        let g = rgba(json!([
            {"at":0,"color":RED},
            {"at":0.5,"color":[0,255,0]},
            {"at":1,"color":BLUE}
        ]));
        let exact = fill_gradient_colour_at(&g, 100.0, 10.0, 201.0, 20.0);
        assert_eq!(exact, [0, 255, 0]);
    }

    #[test]
    fn caps_at_64_stops() {
        let many: Vec<_> = (0..5000)
            .map(|i| json!({"at": (i % 100) as f64 / 100.0, "color": [i % 256, 0, 0]}))
            .collect();
        let g = rgba(serde_json::Value::Array(many));
        assert!(g.stops.len() <= MAX_GRADIENT_STOPS);
    }
}
