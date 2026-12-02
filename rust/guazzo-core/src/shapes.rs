//! Shape rasterisation, ported from `app/src/engine/shapes.ts`.
//!
//! Shapes are drawn with 4×4 supersampling and composited source-over onto the
//! destination grid. The geometry and coverage math intentionally mirror the
//! TypeScript implementation so the same drag produces the same pixels.

use crate::jsmath::{clamp, js_round, to_u8_clamped};
use crate::mask::PixelMask;
use crate::tile::TileGrid;

pub const SS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShapeKind {
    Rectangle,
    Rounded,
    Ellipse,
    Line,
    Polygon,
    Star,
}

impl ShapeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ShapeKind::Rectangle => "rectangle",
            ShapeKind::Rounded => "rounded",
            ShapeKind::Ellipse => "ellipse",
            ShapeKind::Line => "line",
            ShapeKind::Polygon => "polygon",
            ShapeKind::Star => "star",
        }
    }
}

impl std::str::FromStr for ShapeKind {
    type Err = ();

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Ok(match s {
            "rectangle" => ShapeKind::Rectangle,
            "rounded" => ShapeKind::Rounded,
            "ellipse" => ShapeKind::Ellipse,
            "line" => ShapeKind::Line,
            "polygon" => ShapeKind::Polygon,
            "star" => ShapeKind::Star,
            _ => return Err(()),
        })
    }
}

/// A shape drag in document space. `mask` clips the result exactly like the
/// active selection does in the editor.
pub struct ShapeSpec<'a> {
    pub kind: ShapeKind,
    pub x0: f64,
    pub y0: f64,
    pub x1: f64,
    pub y1: f64,
    pub fill: Option<[u8; 3]>,
    pub fill_alpha: Option<f64>,
    pub stroke: Option<[u8; 3]>,
    pub stroke_width: Option<f64>,
    pub sides: Option<f64>,
    pub inner_ratio: Option<f64>,
    /// corner radius in document pixels, for `Rounded`
    pub radius: Option<f64>,
    pub mask: Option<&'a dyn PixelMask>,
}

impl<'a> ShapeSpec<'a> {
    pub fn new(kind: ShapeKind, x0: f64, y0: f64, x1: f64, y1: f64) -> Self {
        Self {
            kind,
            x0,
            y0,
            x1,
            y1,
            fill: None,
            fill_alpha: None,
            stroke: None,
            stroke_width: None,
            sides: None,
            inner_ratio: None,
            radius: None,
            mask: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Poly {
    pub pts: Vec<[f64; 2]>,
    pub cx: f64,
    pub cy: f64,
}

fn polygon_points(spec: &ShapeSpec) -> Poly {
    let cx = (spec.x0 + spec.x1) / 2.0;
    let cy = (spec.y0 + spec.y1) / 2.0;
    let rx = (spec.x1 - spec.x0).abs() / 2.0;
    let ry = (spec.y1 - spec.y0).abs() / 2.0;
    let sides = spec.sides.unwrap_or(5.0);
    let n = (js_round(sides) as i64).max(3);
    let mut pts = Vec::new();
    if spec.kind == ShapeKind::Polygon {
        for i in 0..n {
            let a =
                -std::f64::consts::PI / 2.0 + (i as f64 / n as f64) * std::f64::consts::PI * 2.0;
            pts.push([cx + a.cos() * rx, cy + a.sin() * ry]);
        }
    } else {
        let inner = clamp(spec.inner_ratio.unwrap_or(0.45), 0.05, 0.95);
        for i in 0..(n * 2) {
            let a = -std::f64::consts::PI / 2.0
                + (i as f64 / (n * 2) as f64) * std::f64::consts::PI * 2.0;
            let f = if i % 2 == 0 { 1.0 } else { inner };
            pts.push([cx + a.cos() * rx * f, cy + a.sin() * ry * f]);
        }
    }
    Poly { pts, cx, cy }
}

/// Even-odd point-in-polygon at a sample point.
fn in_poly(pts: &[[f64; 2]], px: f64, py: f64) -> bool {
    let mut inside = false;
    let n = pts.len();
    if n == 0 {
        return false;
    }
    let mut j = n - 1;
    for i in 0..n {
        let (xi, yi) = (pts[i][0], pts[i][1]);
        let (xj, yj) = (pts[j][0], pts[j][1]);
        if (yi > py) != (yj > py) && px < ((xj - xi) * (py - yi)) / (yj - yi) + xi {
            inside = !inside;
        }
        j = i;
    }
    inside
}

fn dist_to_segment(px: f64, py: f64, ax: f64, ay: f64, bx: f64, by: f64) -> f64 {
    let dx = bx - ax;
    let dy = by - ay;
    let len2 = dx * dx + dy * dy;
    let t = if len2 == 0.0 {
        0.0
    } else {
        (((px - ax) * dx + (py - ay) * dy) / len2).clamp(0.0, 1.0)
    };
    let qx = ax + t * dx;
    let qy = ay + t * dy;
    (px - qx).hypot(py - qy)
}

/// Is a sample point inside a shape? Used for both fill and stroke coverage.
fn inside_at(spec: &ShapeSpec, poly: Option<&Poly>, px: f64, py: f64) -> bool {
    let x0 = spec.x0.min(spec.x1);
    let x1 = spec.x0.max(spec.x1);
    let y0 = spec.y0.min(spec.y1);
    let y1 = spec.y0.max(spec.y1);
    match spec.kind {
        ShapeKind::Rectangle => px >= x0 && px <= x1 && py >= y0 && py <= y1,
        ShapeKind::Ellipse => {
            let rx = (x1 - x0) / 2.0;
            let ry = (y1 - y0) / 2.0;
            if rx <= 0.0 || ry <= 0.0 {
                return false;
            }
            let cx = (x0 + x1) / 2.0;
            let cy = (y0 + y1) / 2.0;
            let dx = (px - cx) / rx;
            let dy = (py - cy) / ry;
            dx * dx + dy * dy <= 1.0
        }
        ShapeKind::Rounded => rounded_box_distance(spec, px, py) <= 0.0,
        ShapeKind::Line => {
            let half = (spec.stroke_width.unwrap_or(2.0) / 2.0).max(0.5);
            dist_to_segment(px, py, spec.x0, spec.y0, spec.x1, spec.y1) <= half
        }
        ShapeKind::Polygon | ShapeKind::Star => {
            poly.map(|p| in_poly(&p.pts, px, py)).unwrap_or(false)
        }
    }
}

/// Signed distance to the edge of a rounded box; negative inside.
fn rounded_box_distance(spec: &ShapeSpec, px: f64, py: f64) -> f64 {
    let rx = (spec.x1 - spec.x0).abs() / 2.0;
    let ry = (spec.y1 - spec.y0).abs() / 2.0;
    let r = clamp(spec.radius.unwrap_or(16.0), 0.0, rx.min(ry));
    let cx = (spec.x0 + spec.x1) / 2.0;
    let cy = (spec.y0 + spec.y1) / 2.0;
    let qx = (px - cx).abs() - (rx - r);
    let qy = (py - cy).abs() - (ry - r);
    qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - r
}

/// Outline distance for stroking a filled shape.
fn on_outline(spec: &ShapeSpec, poly: Option<&Poly>, px: f64, py: f64) -> bool {
    let w = spec.stroke_width.unwrap_or(1.0).max(1.0) / 2.0;
    let x0 = spec.x0.min(spec.x1);
    let x1 = spec.x0.max(spec.x1);
    let y0 = spec.y0.min(spec.y1);
    let y1 = spec.y0.max(spec.y1);
    match spec.kind {
        ShapeKind::Line => false,
        ShapeKind::Rectangle => {
            let near_x = (px - x0).abs() <= w || (px - x1).abs() <= w;
            let near_y = (py - y0).abs() <= w || (py - y1).abs() <= w;
            let in_band_x = px >= x0 - w && px <= x1 + w;
            let in_band_y = py >= y0 - w && py <= y1 + w;
            (near_x && in_band_y) || (near_y && in_band_x)
        }
        ShapeKind::Rounded => rounded_box_distance(spec, px, py).abs() <= w,
        ShapeKind::Ellipse => {
            let rx = (x1 - x0) / 2.0;
            let ry = (y1 - y0) / 2.0;
            if rx <= 0.0 || ry <= 0.0 {
                return false;
            }
            let cx = (x0 + x1) / 2.0;
            let cy = (y0 + y1) / 2.0;
            let d = ((px - cx) / rx).hypot((py - cy) / ry);
            (d - 1.0).abs() * rx.min(ry) <= w
        }
        ShapeKind::Polygon | ShapeKind::Star => {
            let Some(p) = poly else { return false };
            for i in 0..p.pts.len() {
                let a = p.pts[i];
                let b = p.pts[(i + 1) % p.pts.len()];
                if dist_to_segment(px, py, a[0], a[1], b[0], b[1]) <= w {
                    return true;
                }
            }
            false
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShapeRect {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}

/// Outline points for polygon/star shapes, in document coordinates, so a UI
/// can preview exactly the geometry [`draw_shape`] will rasterise.
pub fn shape_polyline(spec: &ShapeSpec) -> Option<Vec<[f64; 2]>> {
    if spec.kind != ShapeKind::Polygon && spec.kind != ShapeKind::Star {
        return None;
    }
    Some(polygon_points(spec).pts)
}

/// Draw a shape into `grid`; returns the affected rect, or `None` if nothing
/// was painted.
pub fn draw_shape(grid: &mut TileGrid, spec: &ShapeSpec) -> Option<ShapeRect> {
    let poly = if spec.kind == ShapeKind::Polygon || spec.kind == ShapeKind::Star {
        Some(polygon_points(spec))
    } else {
        None
    };
    let stroke_w = if spec.stroke.is_some() {
        spec.stroke_width.unwrap_or(1.0).max(1.0)
    } else {
        0.0
    };
    // The line kind is drawn as a thick fill, so its half-width needs padding too.
    let line_half = if spec.kind == ShapeKind::Line {
        (spec.stroke_width.unwrap_or(2.0) / 2.0).ceil()
    } else {
        0.0
    };
    let pad = stroke_w.max(line_half) + 2.0;

    let width = grid.width() as i64;
    let height = grid.height() as i64;
    let x0 = (spec.x0.min(spec.x1) - pad).floor().max(0.0) as i64;
    let y0 = (spec.y0.min(spec.y1) - pad).floor().max(0.0) as i64;
    let x1 = (spec.x0.max(spec.x1) + pad).ceil().min(width as f64) as i64;
    let y1 = (spec.y0.max(spec.y1) + pad).ceil().min(height as f64) as i64;
    if x1 <= x0 || y1 <= y0 {
        return None;
    }

    let w = x1 - x0;
    let h = y1 - y0;
    let mut out = vec![0u8; (w * h * 4) as usize];
    grid.read_rect(x0, y0, w, h, &mut out).ok()?;

    let fill = spec.fill.unwrap_or([0, 0, 0]);
    let stroke = spec.stroke.unwrap_or(fill);
    let fill_alpha = clamp(spec.fill_alpha.unwrap_or(1.0), 0.0, 1.0);
    let stroke_alpha = 1.0;

    let mut touched = false;
    for y in 0..h {
        for x in 0..w {
            let gx = x0 + x;
            let gy = y0 + y;
            let mut fill_cov = 0u32;
            let mut stroke_cov = 0u32;
            for sy in 0..SS {
                for sx in 0..SS {
                    let px = gx as f64 + (sx as f64 + 0.5) / SS as f64;
                    let py = gy as f64 + (sy as f64 + 0.5) / SS as f64;
                    // A stroke is centred on the outline, so the band wins over the fill.
                    if stroke_w > 0.0 && on_outline(spec, poly.as_ref(), px, py) {
                        stroke_cov += 1;
                    } else if inside_at(spec, poly.as_ref(), px, py) {
                        fill_cov += 1;
                    }
                }
            }
            if fill_cov == 0 && stroke_cov == 0 {
                continue;
            }
            let mask_a = spec
                .mask
                .map(|m| m.alpha_at(gx, gy) as f64 / 255.0)
                .unwrap_or(1.0);
            if mask_a <= 0.0 {
                continue;
            }
            let di = ((y * w + x) * 4) as usize;
            let mut r = out[di] as f64;
            let mut g = out[di + 1] as f64;
            let mut b = out[di + 2] as f64;
            let mut a = out[di + 3] as f64 / 255.0;

            let fill_cov = fill_cov as f64 / (SS * SS) as f64;
            let stroke_cov = stroke_cov as f64 / (SS * SS) as f64;
            if fill_cov > 0.0 {
                let sa = fill_cov * fill_alpha * mask_a;
                let na = sa + a * (1.0 - sa);
                if na > 0.0 {
                    r = (fill[0] as f64 * sa + r * a * (1.0 - sa)) / na;
                    g = (fill[1] as f64 * sa + g * a * (1.0 - sa)) / na;
                    b = (fill[2] as f64 * sa + b * a * (1.0 - sa)) / na;
                    a = na;
                }
            }
            if stroke_cov > 0.0 {
                let sa = stroke_cov * stroke_alpha * mask_a;
                let na = sa + a * (1.0 - sa);
                if na > 0.0 {
                    r = (stroke[0] as f64 * sa + r * a * (1.0 - sa)) / na;
                    g = (stroke[1] as f64 * sa + g * a * (1.0 - sa)) / na;
                    b = (stroke[2] as f64 * sa + b * a * (1.0 - sa)) / na;
                    a = na;
                }
            }
            out[di] = to_u8_clamped(r);
            out[di + 1] = to_u8_clamped(g);
            out[di + 2] = to_u8_clamped(b);
            out[di + 3] = to_u8_clamped(a * 255.0);
            touched = true;
        }
    }
    if !touched {
        return None;
    }
    grid.write_rect(x0, y0, w, h, &out).ok()?;
    Some(ShapeRect { x: x0, y: y0, w, h })
}

/// Build a selection from the same geometry (path → selection).
pub fn shape_selection(
    width: i64,
    height: i64,
    spec: &ShapeSpec,
    sink: &mut dyn FnMut(i64, i64, u8),
) {
    let poly = if spec.kind == ShapeKind::Polygon || spec.kind == ShapeKind::Star {
        Some(polygon_points(spec))
    } else {
        None
    };
    let pad = (spec.stroke_width.unwrap_or(1.0) + 1.0).max(2.0);
    let x0 = (spec.x0.min(spec.x1) - pad).floor().max(0.0) as i64;
    let y0 = (spec.y0.min(spec.y1) - pad).floor().max(0.0) as i64;
    let x1 = (spec.x0.max(spec.x1) + pad).ceil().min(width as f64) as i64;
    let y1 = (spec.y0.max(spec.y1) + pad).ceil().min(height as f64) as i64;
    for y in y0..y1 {
        for x in x0..x1 {
            let mut cov = 0u32;
            for sy in 0..SS {
                for sx in 0..SS {
                    let px = x as f64 + (sx as f64 + 0.5) / SS as f64;
                    let py = y as f64 + (sy as f64 + 0.5) / SS as f64;
                    if inside_at(spec, poly.as_ref(), px, py) {
                        cov += 1;
                    }
                }
            }
            if cov == 0 {
                continue;
            }
            sink(
                x,
                y,
                js_round((cov as f64 / (SS * SS) as f64) * 255.0) as u8,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mask::SelectionMask;

    fn px(g: &TileGrid, x: i64, y: i64) -> [u8; 4] {
        let mut out = [0u8; 4];
        g.read_rect(x, y, 1, 1, &mut out).unwrap();
        out
    }

    #[test]
    fn rounded_rectangle_keeps_corners_empty() {
        let mut g = TileGrid::new(128, 128).unwrap();
        let mut spec = ShapeSpec::new(ShapeKind::Rounded, 10.0, 10.0, 110.0, 110.0);
        spec.radius = Some(20.0);
        spec.fill = Some([255, 0, 0]);
        assert!(draw_shape(&mut g, &spec).is_some());
        assert_eq!(px(&g, 11, 11)[3], 0);
        assert_eq!(px(&g, 60, 60)[3], 255);
        assert_eq!(px(&g, 60, 10)[3], 255);

        let mut g2 = TileGrid::new(128, 128).unwrap();
        spec.radius = Some(0.0);
        assert!(draw_shape(&mut g2, &spec).is_some());
        assert_eq!(px(&g2, 11, 11)[3], 255);
    }

    #[test]
    fn filled_rectangle_covers_exactly_its_rect() {
        let mut g = TileGrid::new(40, 40).unwrap();
        let mut spec = ShapeSpec::new(ShapeKind::Rectangle, 10.0, 12.0, 20.0, 22.0);
        spec.fill = Some([255, 0, 0]);
        draw_shape(&mut g, &spec);
        assert_eq!(px(&g, 15, 17)[0], 255);
        assert_eq!(px(&g, 15, 17)[3], 255);
        assert_eq!(px(&g, 10, 12)[3], 255);
        assert_eq!(px(&g, 9, 17)[3], 0);
        assert_eq!(px(&g, 21, 17)[3], 0);
    }

    #[test]
    fn ellipse_is_round_and_antialiased() {
        let mut g = TileGrid::new(40, 40).unwrap();
        let mut spec = ShapeSpec::new(ShapeKind::Ellipse, 5.0, 5.0, 35.0, 35.0);
        spec.fill = Some([0, 128, 255]);
        draw_shape(&mut g, &spec);
        assert_eq!(px(&g, 20, 20)[3], 255);
        assert_eq!(px(&g, 6, 6)[3], 0);
        assert_eq!(px(&g, 20, 4)[3], 0);
        assert!(px(&g, 20, 6)[3] > 200);
        let mut partial = 0;
        for x in 5..=35 {
            for y in 5..=35 {
                let a = px(&g, x, y)[3];
                if a > 0 && a < 255 {
                    partial += 1;
                }
            }
        }
        assert!(partial > 0);
    }

    #[test]
    fn polygon_diamond_and_star_hollows() {
        let mut g = TileGrid::new(40, 40).unwrap();
        let mut spec = ShapeSpec::new(ShapeKind::Polygon, 5.0, 5.0, 35.0, 35.0);
        spec.sides = Some(4.0);
        spec.fill = Some([10, 200, 10]);
        draw_shape(&mut g, &spec);
        assert_eq!(px(&g, 20, 20)[3], 255);
        assert_eq!(px(&g, 6, 6)[3], 0);

        let mut g2 = TileGrid::new(60, 60).unwrap();
        let mut star = ShapeSpec::new(ShapeKind::Star, 5.0, 5.0, 55.0, 55.0);
        star.sides = Some(5.0);
        star.inner_ratio = Some(0.4);
        star.fill = Some([255, 200, 0]);
        draw_shape(&mut g2, &star);
        assert_eq!(px(&g2, 30, 30)[3], 255);
        let mut hollow = 0;
        for x in 5..=55 {
            for y in 5..=55 {
                if px(&g2, x, y)[3] == 0 {
                    hollow += 1;
                }
            }
        }
        assert!(hollow > 100);
    }

    #[test]
    fn line_uses_stroke_width() {
        let mut g = TileGrid::new(40, 40).unwrap();
        let mut spec = ShapeSpec::new(ShapeKind::Line, 5.0, 20.0, 35.0, 20.0);
        spec.stroke_width = Some(6.0);
        spec.fill = Some([0, 0, 0]);
        draw_shape(&mut g, &spec);
        assert_eq!(px(&g, 20, 20)[3], 255);
        assert_eq!(px(&g, 20, 22)[3], 255);
        assert_eq!(px(&g, 20, 30)[3], 0);
        assert_eq!(px(&g, 20, 16)[3], 0);
    }

    #[test]
    fn stroke_band_leaves_fill_alpha_zero_interior_empty() {
        let mut g = TileGrid::new(40, 40).unwrap();
        let mut spec = ShapeSpec::new(ShapeKind::Rectangle, 10.0, 10.0, 30.0, 30.0);
        spec.fill = Some([200, 200, 200]);
        spec.fill_alpha = Some(0.0);
        spec.stroke = Some([255, 0, 0]);
        spec.stroke_width = Some(2.0);
        draw_shape(&mut g, &spec);
        assert!(px(&g, 10, 20)[0] > 150);
        assert_eq!(px(&g, 20, 20)[3], 0);
    }

    #[test]
    fn drawing_respects_selection_mask() {
        let mut g = TileGrid::new(40, 40).unwrap();
        let mut mask = SelectionMask::new(40, 40);
        mask.select_rect(0.0, 0.0, 20.0, 40.0);
        let mut spec = ShapeSpec::new(ShapeKind::Rectangle, 0.0, 0.0, 40.0, 40.0);
        spec.fill = Some([0, 0, 255]);
        spec.mask = Some(&mask);
        draw_shape(&mut g, &spec);
        assert_eq!(px(&g, 5, 20)[3], 255);
        assert_eq!(px(&g, 25, 20)[3], 0);
    }

    #[test]
    fn shape_selection_fills_the_same_area() {
        let mut mask = SelectionMask::new(40, 40);
        let spec = ShapeSpec::new(ShapeKind::Ellipse, 5.0, 5.0, 35.0, 35.0);
        shape_selection(40, 40, &spec, &mut |x, y, a| mask.set_alpha(x, y, a));
        assert_eq!(mask.alpha_at(20, 20), 255);
        assert_eq!(mask.alpha_at(6, 6), 0);
    }

    #[test]
    fn shape_polyline_exposes_rasterised_geometry() {
        assert!(
            shape_polyline(&ShapeSpec::new(ShapeKind::Rectangle, 0.0, 0.0, 10.0, 10.0)).is_none()
        );
        assert!(
            shape_polyline(&ShapeSpec::new(ShapeKind::Ellipse, 0.0, 0.0, 10.0, 10.0)).is_none()
        );
        let mut p = ShapeSpec::new(ShapeKind::Polygon, 0.0, 0.0, 20.0, 20.0);
        p.sides = Some(5.0);
        assert_eq!(shape_polyline(&p).unwrap().len(), 5);
        let mut s = ShapeSpec::new(ShapeKind::Star, 0.0, 0.0, 20.0, 20.0);
        s.sides = Some(6.0);
        s.inner_ratio = Some(0.4);
        assert_eq!(shape_polyline(&s).unwrap().len(), 12);
    }
}
