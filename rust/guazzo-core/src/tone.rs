//! Tonal lookup-table builders shared by the destructive adjustments and the
//! live adjustment editor. Pixel application lives in `tone_ops` once grids
//! are available; these are the pure, testable curve recipes.

use serde::{Deserialize, Serialize};

pub type Lut = [u8; 256];

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct LevelsOptions {
    pub in_black: f64,
    pub in_white: f64,
    pub gamma: f64,
    pub out_black: f64,
    pub out_white: f64,
}

pub const IDENTITY_LEVELS: LevelsOptions = LevelsOptions {
    in_black: 0.0,
    in_white: 255.0,
    gamma: 1.0,
    out_black: 0.0,
    out_white: 255.0,
};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CurvePoint {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MapStop {
    pub pos: f64,
    pub color: [f64; 3],
}

fn clamp(v: f64, lo: f64, hi: f64) -> f64 {
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}

fn clamp_byte(v: f64) -> f64 {
    clamp(v, 0.0, 255.0)
}

/// Uint8ClampedArray assignment: clamp, then round half to even.
fn store_byte(v: f64) -> u8 {
    let v = clamp_byte(v);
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

pub fn build_lut(f: impl Fn(f64) -> f64) -> Lut {
    let mut lut = [0u8; 256];
    for (i, slot) in lut.iter_mut().enumerate() {
        *slot = store_byte(f(i as f64));
    }
    lut
}

pub fn levels_lut(o: &LevelsOptions) -> Lut {
    let in_b = clamp(o.in_black, 0.0, 255.0);
    let in_w = clamp(o.in_white, in_b + 1.0, 255.0);
    let g = clamp(o.gamma, 0.1, 9.0);
    let out_b = clamp(o.out_black, 0.0, 255.0);
    let out_w = clamp(o.out_white, out_b, 255.0);
    let inv_g = 1.0 / g;
    build_lut(|v| {
        let mut t = (v - in_b) / (in_w - in_b);
        t = clamp(t, 0.0, 1.0);
        t = t.powf(inv_g);
        out_b + t * (out_w - out_b)
    })
}

/// Fritsch–Carlson monotone cubic Hermite through the control points.
pub fn curve_lut(points: &[CurvePoint]) -> Lut {
    let mut pts: Vec<CurvePoint> = points
        .iter()
        .map(|p| CurvePoint {
            x: clamp(p.x, 0.0, 255.0),
            y: clamp(p.y, 0.0, 255.0),
        })
        .collect();
    pts.sort_by(|a, b| a.x.partial_cmp(&b.x).unwrap_or(std::cmp::Ordering::Equal));
    if pts.is_empty() {
        return build_lut(|v| v);
    }
    if pts.len() == 1 {
        let y = pts[0].y;
        return build_lut(|_| y);
    }
    let n = pts.len();
    let mut dx = Vec::with_capacity(n - 1);
    let mut slope = Vec::with_capacity(n - 1);
    for i in 0..n - 1 {
        let d = pts[i + 1].x - pts[i].x;
        dx.push(d);
        slope.push(if d == 0.0 {
            0.0
        } else {
            (pts[i + 1].y - pts[i].y) / d
        });
    }
    let mut m = vec![0.0; n];
    m[0] = slope[0];
    for i in 1..n - 1 {
        let s0 = slope[i - 1];
        let s1 = slope[i];
        m[i] = if s0 * s1 <= 0.0 { 0.0 } else { (s0 + s1) / 2.0 };
    }
    m[n - 1] = slope[n - 2];
    for i in 0..n - 1 {
        let s = slope[i];
        if s == 0.0 {
            m[i] = 0.0;
            m[i + 1] = 0.0;
            continue;
        }
        let a = m[i] / s;
        let b = m[i + 1] / s;
        let h = a.hypot(b);
        if h > 3.0 {
            let t = 3.0 / h;
            m[i] = t * a * s;
            m[i + 1] = t * b * s;
        }
    }
    build_lut(|v| {
        if v <= pts[0].x {
            return pts[0].y;
        }
        let last = pts[n - 1];
        if v >= last.x {
            return last.y;
        }
        let mut i = 0;
        while i < n - 2 && v > pts[i + 1].x {
            i += 1;
        }
        let h = dx[i];
        let t = (v - pts[i].x) / h.max(1e-6);
        let t2 = t * t;
        let t3 = t2 * t;
        let y0 = pts[i].y;
        let y1 = pts[i + 1].y;
        (2.0 * t3 - 3.0 * t2 + 1.0) * y0
            + (t3 - 2.0 * t2 + t) * h * m[i]
            + (-2.0 * t3 + 3.0 * t2) * y1
            + (t3 - t2) * h * m[i + 1]
    })
}

/// Stops in ramp order (stable for equal positions, like JS `Array.sort`).
pub fn sort_map_stops(stops: &[MapStop]) -> Vec<MapStop> {
    let mut out = stops.to_vec();
    out.sort_by(|a, b| {
        a.pos
            .partial_cmp(&b.pos)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    out
}

/// Colour at ramp position `t` (0..1), held at both ends.
pub fn sample_map_stops(sorted: &[MapStop], t: f64) -> [f64; 3] {
    if sorted.is_empty() {
        return [0.0, 0.0, 0.0];
    }
    if t <= sorted[0].pos {
        return sorted[0].color;
    }
    let last = sorted[sorted.len() - 1];
    if t >= last.pos {
        return last.color;
    }
    let mut i = 0;
    while i < sorted.len() - 2 && t > sorted[i + 1].pos {
        i += 1;
    }
    let a = sorted[i];
    let b = sorted[i + 1];
    let u = (t - a.pos) / (b.pos - a.pos).max(1e-6);
    [
        a.color[0] + (b.color[0] - a.color[0]) * u,
        a.color[1] + (b.color[1] - a.color[1]) * u,
        a.color[2] + (b.color[2] - a.color[2]) * u,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identity_levels_are_identity() {
        let lut = levels_lut(&IDENTITY_LEVELS);
        for (v, byte) in lut.iter().enumerate() {
            assert_eq!(*byte, v as u8);
        }
    }

    #[test]
    fn levels_stretch_and_squash() {
        let lut = levels_lut(&LevelsOptions {
            in_black: 50.0,
            in_white: 200.0,
            gamma: 1.0,
            out_black: 0.0,
            out_white: 255.0,
        });
        assert_eq!(lut[50], 0);
        assert_eq!(lut[200], 255);
        let bright = levels_lut(&LevelsOptions {
            gamma: 2.0,
            ..IDENTITY_LEVELS
        });
        assert!(bright[128] > 128);
        let squash = levels_lut(&LevelsOptions {
            out_black: 50.0,
            out_white: 150.0,
            ..IDENTITY_LEVELS
        });
        assert_eq!(squash[0], 50);
        assert_eq!(squash[255], 150);
    }

    #[test]
    fn curve_passes_through_points_and_pins_ends() {
        let lut = curve_lut(&[
            CurvePoint { x: 0.0, y: 0.0 },
            CurvePoint { x: 128.0, y: 200.0 },
            CurvePoint { x: 255.0, y: 255.0 },
        ]);
        assert_eq!(lut[0], 0);
        assert_eq!(lut[128], 200);
        assert_eq!(lut[255], 255);
        assert!(lut[64] > 64);
        assert!(lut[192] > 192);
    }

    #[test]
    fn single_point_curve_is_flat() {
        let lut = curve_lut(&[CurvePoint { x: 128.0, y: 64.0 }]);
        assert!(lut.iter().all(|v| *v == 64));
    }

    #[test]
    fn map_stops_sort_and_hold_at_ends() {
        let stops = vec![
            MapStop {
                pos: 1.0,
                color: [255.0, 255.0, 255.0],
            },
            MapStop {
                pos: 0.0,
                color: [0.0, 0.0, 0.0],
            },
        ];
        let sorted = sort_map_stops(&stops);
        assert_eq!(sorted[0].pos, 0.0);
        assert_eq!(sample_map_stops(&sorted, -1.0), [0.0, 0.0, 0.0]);
        assert_eq!(sample_map_stops(&sorted, 2.0), [255.0, 255.0, 255.0]);
        assert_eq!(sample_map_stops(&sorted, 0.5), [127.5, 127.5, 127.5]);
        assert_eq!(sample_map_stops(&[], 0.5), [0.0, 0.0, 0.0]);
    }
}
