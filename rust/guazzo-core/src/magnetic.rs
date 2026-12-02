//! Magnetic lasso: snap a hand-drawn outline onto the strongest nearby edge.
//!
//! Port of `app/src/engine/magnetic.ts`. Snapping happens on release, not live.

use crate::jsmath::js_round;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pt {
    pub x: f64,
    pub y: f64,
}

fn luma_at(px: &[u8], w: i64, h: i64, x: i64, y: i64) -> f64 {
    if x < 0 || y < 0 || x >= w || y >= h {
        return 0.0;
    }
    let i = ((y * w + x) * 4) as usize;
    px[i] as f64 * 0.299 + px[i + 1] as f64 * 0.587 + px[i + 2] as f64 * 0.114
}

/// Sobel magnitude at (x,y); 0 outside the image, including its one-pixel frame.
pub fn edge_magnitude(px: &[u8], w: i64, h: i64, x: i64, y: i64) -> f64 {
    if x < 1 || y < 1 || x >= w - 1 || y >= h - 1 {
        return 0.0;
    }
    let l = |xx: i64, yy: i64| luma_at(px, w, h, xx, yy);
    let gx = -l(x - 1, y - 1) + l(x + 1, y - 1) - 2.0 * l(x - 1, y) + 2.0 * l(x + 1, y)
        - l(x - 1, y + 1)
        + l(x + 1, y + 1);
    let gy = -l(x - 1, y - 1) - 2.0 * l(x, y - 1) - l(x + 1, y - 1)
        + l(x - 1, y + 1)
        + 2.0 * l(x, y + 1)
        + l(x + 1, y + 1);
    (gx * gx + gy * gy).sqrt()
}

/// Move each point to the strongest edge within `radius` (Chebyshev square).
pub fn snap_to_edges(px: &[u8], w: i64, h: i64, points: &[Pt], radius: f64) -> Vec<Pt> {
    let r = 1i64.max(js_round(radius) as i64);
    let mut out = Vec::with_capacity(points.len());
    for p in points {
        let cx = js_round(p.x) as i64;
        let cy = js_round(p.y) as i64;
        let mut best_x = cx;
        let mut best_y = cy;
        let mut best = edge_magnitude(px, w, h, cx, cy);
        let mut best_dist = 0i64;
        for dy in -r..=r {
            for dx in -r..=r {
                if dx == 0 && dy == 0 {
                    continue;
                }
                let x = cx + dx;
                let y = cy + dy;
                if x < 0 || y < 0 || x >= w || y >= h {
                    continue;
                }
                let m = edge_magnitude(px, w, h, x, y);
                let dist = dx.abs() + dy.abs();
                if m > best + 1e-6 || ((m - best).abs() <= 1e-6 && dist < best_dist) {
                    best = m;
                    best_dist = dist;
                    best_x = x;
                    best_y = y;
                }
            }
        }
        out.push(Pt {
            x: best_x as f64,
            y: best_y as f64,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flat_image_keeps_points_where_they_are() {
        let px = vec![128u8; 20 * 20 * 4];
        let pts = [Pt { x: 7.4, y: 9.6 }];
        let out = snap_to_edges(&px, 20, 20, &pts, 4.0);
        assert_eq!(out[0], Pt { x: 7.0, y: 10.0 });
    }

    #[test]
    fn vertical_edge_pulls_points_onto_the_nearest_line() {
        let mut px = vec![0u8; 20 * 20 * 4];
        for y in 0..20 {
            for x in 0..20 {
                let i = (y * 20 + x) * 4;
                let v = if x < 10 { 0 } else { 255 };
                px[i] = v;
                px[i + 1] = v;
                px[i + 2] = v;
                px[i + 3] = 255;
            }
        }
        let out = snap_to_edges(&px, 20, 20, &[Pt { x: 12.0, y: 5.0 }], 3.0);
        assert_eq!(out[0].x, 10.0);
        assert_eq!(out[0].y, 5.0);
    }

    #[test]
    fn equal_gradients_pick_the_nearest_candidate() {
        // A uniform step edge has the same magnitude everywhere; a point one
        // pixel away must not jump to the corner of the search square.
        let mut px = vec![0u8; 12 * 12 * 4];
        for y in 0..12 {
            for x in 0..12 {
                let i = (y * 12 + x) * 4;
                let v = if x < 5 { 0 } else { 200 };
                px[i] = v;
                px[i + 3] = 255;
            }
        }
        let out = snap_to_edges(&px, 12, 12, &[Pt { x: 4.0, y: 6.0 }], 4.0);
        assert_eq!(out[0].x, 4.0);
        assert_eq!(out[0].y, 6.0);
    }
}
