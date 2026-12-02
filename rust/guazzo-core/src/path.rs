//! Pen-tool geometry, ported from `app/src/engine/path.ts`.
//!
//! Straight segments are the default: a Catmull–Rom curve through the four
//! corners of a square bulges its edges outwards. Handles are honoured when a
//! user drags one, and `smooth` is only for densely clicked curves.

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PathAnchor {
    pub x: f64,
    pub y: f64,
    /// Outgoing bezier handle, relative to the anchor.
    pub hx: Option<f64>,
    pub hy: Option<f64>,
}

impl PathAnchor {
    pub fn new(x: f64, y: f64) -> Self {
        Self {
            x,
            y,
            hx: None,
            hy: None,
        }
    }

    pub fn with_handle(x: f64, y: f64, hx: f64, hy: f64) -> Self {
        Self {
            x,
            y,
            hx: Some(hx),
            hy: Some(hy),
        }
    }

    fn has_handle(&self) -> bool {
        self.hx.unwrap_or(0.0) != 0.0 || self.hy.unwrap_or(0.0) != 0.0
    }
}

/// Points emitted per segment.
pub const PATH_STEPS: i64 = 12;

/// Minimum drag distance that turns a click into a bezier handle.
pub const PEN_DRAG_MIN: f64 = 3.0;

fn catmull(p0: f64, p1: f64, p2: f64, p3: f64, t: f64) -> f64 {
    let t2 = t * t;
    let t3 = t2 * t;
    0.5 * (2.0 * p1
        + (-p0 + p2) * t
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
        + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3)
}

/// A shaky click must not create a handle; dragging an existing handle back to
/// its anchor must retract it.
pub fn pen_handle_for(a: &PathAnchor, dx: f64, dy: f64) -> PathAnchor {
    let had = a.hx.is_some() || a.hy.is_some();
    if dx.hypot(dy) <= PEN_DRAG_MIN {
        return if had { PathAnchor::new(a.x, a.y) } else { *a };
    }
    PathAnchor {
        x: a.x,
        y: a.y,
        hx: Some(dx),
        hy: Some(dy),
    }
}

/// Flatten a list of anchors into a polyline.
pub fn flatten_path(
    anchors: &[PathAnchor],
    closed: bool,
    steps: i64,
    smooth: bool,
) -> Vec<[f64; 2]> {
    let n = anchors.len();
    if n == 0 {
        return Vec::new();
    }
    if n == 1 {
        return vec![[anchors[0].x, anchors[0].y]];
    }
    if anchors.iter().any(PathAnchor::has_handle) {
        return flatten_handles(anchors, closed, steps);
    }
    if n == 2 || !smooth {
        return anchors.iter().map(|a| [a.x, a.y]).collect();
    }

    let at = |i: i64| -> &PathAnchor {
        if closed {
            let k = ((i % n as i64) + n as i64) % n as i64;
            &anchors[k as usize]
        } else {
            let k = i.max(0).min(n as i64 - 1);
            &anchors[k as usize]
        }
    };

    let segs = if closed { n as i64 } else { n as i64 - 1 };
    let per = steps.max(2);
    let mut out = vec![[anchors[0].x, anchors[0].y]];
    for i in 0..segs {
        let p0 = at(i - 1);
        let p1 = at(i);
        let p2 = at(i + 1);
        let p3 = at(i + 2);
        for s in 1..=per {
            let t = s as f64 / per as f64;
            out.push([
                catmull(p0.x, p1.x, p2.x, p3.x, t),
                catmull(p0.y, p1.y, p2.y, p3.y, t),
            ]);
        }
    }
    out
}

/// Cubic-bezier flattening for handle anchors. Each segment runs from anchor i
/// to i+1 with control points `i + out` and `(i+1) - out`.
fn flatten_handles(anchors: &[PathAnchor], closed: bool, steps: i64) -> Vec<[f64; 2]> {
    let n = anchors.len();
    let segs = if closed { n } else { n - 1 };
    let per = steps.max(2);
    let mut out = vec![[anchors[0].x, anchors[0].y]];
    for i in 0..segs {
        let a = &anchors[if closed { i % n } else { i }];
        let Some(b) = (if closed {
            Some(&anchors[(i + 1) % n])
        } else {
            anchors.get(i + 1)
        }) else {
            break;
        };
        let ax = a.x;
        let ay = a.y;
        let bx = b.x;
        let by = b.y;
        let ahx = a.hx.unwrap_or(0.0);
        let ahy = a.hy.unwrap_or(0.0);
        let bhx = b.hx.unwrap_or(0.0);
        let bhy = b.hy.unwrap_or(0.0);
        let c1x = ax + ahx;
        let c1y = ay + ahy;
        let c2x = bx - bhx;
        let c2y = by - bhy;
        for s in 1..=per {
            let t = s as f64 / per as f64;
            let u = 1.0 - t;
            out.push([
                u * u * u * ax + 3.0 * u * u * t * c1x + 3.0 * u * t * t * c2x + t * t * t * bx,
                u * u * u * ay + 3.0 * u * u * t * c1y + 3.0 * u * t * t * c2y + t * t * t * by,
            ]);
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PathBounds {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}

/// Integer bounding box of a polyline, expanded by one pixel for the AA edge.
pub fn path_bounds(points: &[[f64; 2]]) -> Option<PathBounds> {
    if points.is_empty() {
        return None;
    }
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for [x, y] in points {
        if *x < min_x {
            min_x = *x;
        }
        if *y < min_y {
            min_y = *y;
        }
        if *x > max_x {
            max_x = *x;
        }
        if *y > max_y {
            max_y = *y;
        }
    }
    let fx = min_x.floor();
    let fy = min_y.floor();
    Some(PathBounds {
        x: fx as i64 - 1,
        y: fy as i64 - 1,
        w: (max_x.ceil() - fx) as i64 + 2,
        h: (max_y.ceil() - fy) as i64 + 2,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mask::{PixelMask, SelectionMask};

    fn area(m: &SelectionMask) -> f64 {
        let mut sum = 0u64;
        for y in 0..m.height() {
            for x in 0..m.width() {
                sum += m.alpha_at(x, y) as u64;
            }
        }
        sum as f64 / 255.0
    }

    #[test]
    fn corner_path_is_exactly_its_anchors() {
        let pts = flatten_path(
            &[
                PathAnchor::new(10.0, 10.0),
                PathAnchor::new(40.0, 10.0),
                PathAnchor::new(40.0, 40.0),
            ],
            true,
            PATH_STEPS,
            false,
        );
        assert_eq!(pts, vec![[10.0, 10.0], [40.0, 10.0], [40.0, 40.0]]);
    }

    #[test]
    fn two_anchors_stay_a_straight_line() {
        let pts = flatten_path(
            &[PathAnchor::new(0.0, 0.0), PathAnchor::new(10.0, 0.0)],
            false,
            PATH_STEPS,
            false,
        );
        assert_eq!(pts, vec![[0.0, 0.0], [10.0, 0.0]]);
    }

    #[test]
    fn closed_triangle_keeps_corners() {
        let tri = [
            PathAnchor::new(4.0, 4.0),
            PathAnchor::new(36.0, 4.0),
            PathAnchor::new(20.0, 32.0),
        ];
        let pts = flatten_path(&tri, true, 4, true);
        assert_eq!(pts[0], [4.0, 4.0]);
        for a in tri {
            assert!(pts
                .iter()
                .any(|p| (p[0] - a.x).abs() < 0.001 && (p[1] - a.y).abs() < 0.001));
        }
    }

    #[test]
    fn pen_path_rasterises_to_the_right_area() {
        let mut m = SelectionMask::new(64, 64);
        let pts = flatten_path(
            &[
                PathAnchor::new(10.0, 10.0),
                PathAnchor::new(40.0, 10.0),
                PathAnchor::new(40.0, 40.0),
                PathAnchor::new(10.0, 40.0),
            ],
            true,
            PATH_STEPS,
            false,
        );
        assert!(m.select_polygon(&pts, true));
        let a = area(&m);
        assert!((a - 900.0).abs() < 40.0, "area {a} should be about 900");
    }

    #[test]
    fn smoothed_circle_stays_round() {
        let mut anchors = Vec::new();
        for i in 0..16 {
            let t = (i as f64 / 16.0) * std::f64::consts::PI * 2.0;
            anchors.push(PathAnchor::new(
                32.0 + t.cos() * 20.0,
                32.0 + t.sin() * 20.0,
            ));
        }
        let pts = flatten_path(&anchors, true, 6, true);
        let mut m = SelectionMask::new(64, 64);
        m.select_polygon(&pts, true);
        let expected = std::f64::consts::PI * 20.0 * 20.0;
        let got = area(&m);
        assert!(
            got > expected * 0.9 && got < expected * 1.1,
            "circle area {got} vs {expected}"
        );
        assert!(m.alpha_at(32, 32) > 128);
        assert_eq!(m.alpha_at(1, 1), 0);
    }

    #[test]
    fn bounds_cover_path_plus_one_pixel() {
        let pts = flatten_path(
            &[
                PathAnchor::new(5.2, 6.8),
                PathAnchor::new(20.1, 30.4),
                PathAnchor::new(2.5, 18.0),
            ],
            true,
            PATH_STEPS,
            false,
        );
        let b = path_bounds(&pts).unwrap();
        assert_eq!(b.x, 1);
        assert_eq!(b.y, 5);
        assert_eq!(b.x + b.w, 22);
        assert!(path_bounds(&[]).is_none());
    }

    #[test]
    fn dragged_handle_curves_only_its_segments() {
        let anchors = [
            PathAnchor::new(0.0, 0.0),
            PathAnchor::with_handle(20.0, 0.0, 0.0, 12.0),
            PathAnchor::new(40.0, 0.0),
        ];
        let pts = flatten_path(&anchors, false, PATH_STEPS, false);
        let near_first: Vec<f64> = pts
            .iter()
            .filter(|p| p[0] > 4.0 && p[0] < 16.0)
            .map(|p| p[1])
            .collect();
        let near_second: Vec<f64> = pts
            .iter()
            .filter(|p| p[0] > 24.0 && p[0] < 36.0)
            .map(|p| p[1])
            .collect();
        assert!(near_first.iter().cloned().fold(f64::INFINITY, f64::min) < -4.0);
        assert!(
            near_second
                .iter()
                .cloned()
                .fold(f64::NEG_INFINITY, f64::max)
                > 4.0
        );
        assert_eq!(pts[0], [0.0, 0.0]);
        assert_eq!(*pts.last().unwrap(), [40.0, 0.0]);
    }

    #[test]
    fn zero_handles_keep_straight_corners() {
        let zig = [
            PathAnchor::with_handle(0.0, 0.0, 0.0, 0.0),
            PathAnchor::new(10.0, 10.0),
            PathAnchor::new(20.0, 0.0),
        ];
        assert_eq!(
            flatten_path(&zig, false, PATH_STEPS, false),
            vec![[0.0, 0.0], [10.0, 10.0], [20.0, 0.0]]
        );
    }

    #[test]
    fn pen_handle_drag_and_wobble() {
        let a = PathAnchor::new(10.0, 10.0);
        assert_eq!(pen_handle_for(&a, 1.0, -2.0), a);
        assert_eq!(pen_handle_for(&a, 3.0, 0.0).hx, None);
        let bent = pen_handle_for(&a, 20.0, -5.0);
        assert_eq!(bent.hx, Some(20.0));
        assert_eq!(bent.hy, Some(-5.0));
        assert_eq!(bent.x, 10.0);

        let handled = PathAnchor::with_handle(10.0, 10.0, 40.0, 0.0);
        let bent = pen_handle_for(&handled, 60.0, 0.0);
        assert_eq!(bent.hx, Some(60.0));
        let retracted = pen_handle_for(&bent, 1.0, 1.0);
        assert_eq!(retracted.hx, None);
        assert_eq!(retracted.hy, None);
        assert_eq!(
            pen_handle_for(&PathAnchor::new(4.0, 4.0), 1.0, 0.0).hx,
            None
        );
        assert_eq!(
            pen_handle_for(&PathAnchor::new(4.0, 4.0), 30.0, 0.0).hx,
            Some(30.0)
        );
    }
}
