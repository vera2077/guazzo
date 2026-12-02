//! Full Free Transform: projective/skew/warp extensions to `transform`.
//!
//! The original `TransformSpec` stays intact for existing callers. These ops
//! add skew, perspective, bounded warp grids, reference points and selected-
//! content transforms without editing protected TypeScript files.

use crate::document::Layer;
use crate::jsmath::to_u8_clamped;
use crate::mask::{PixelMask, Rect, SelectionMask};
use crate::sample::{empty_sample, sample_premul, straight_rgb};
use crate::textmap::recipe_after_transform;
use crate::tile::TileGrid;
use crate::transform::{grid_bbox, TransformSpec};

/// Bounded displacement grid. `offsets` is row-major `grid * grid` pairs.
#[derive(Debug, Clone)]
pub struct WarpSpec {
    pub enabled: bool,
    pub grid: usize,
    pub offsets: Vec<[f64; 2]>,
}

impl Default for WarpSpec {
    fn default() -> Self {
        Self {
            enabled: false,
            grid: 5,
            offsets: vec![[0.0, 0.0]; 25],
        }
    }
}

/// Full free-transform parameters. Perspective weights are radial pulls on
/// the four corners in TL, TR, BR, BL order; 0.0 is no perspective.
#[derive(Debug, Clone)]
pub struct FullTransformSpec {
    pub angle_deg: f64,
    pub scale_x: f64,
    pub scale_y: f64,
    pub dx: f64,
    pub dy: f64,
    pub skew_x: f64,
    pub skew_y: f64,
    pub perspective: [f64; 4],
    /// Reference point as fractions of the content box; default centre.
    pub reference: [f64; 2],
    pub warp: WarpSpec,
}

impl Default for FullTransformSpec {
    fn default() -> Self {
        Self {
            angle_deg: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            dx: 0.0,
            dy: 0.0,
            skew_x: 0.0,
            skew_y: 0.0,
            perspective: [0.0; 4],
            reference: [0.5, 0.5],
            warp: WarpSpec::default(),
        }
    }
}

impl From<TransformSpec> for FullTransformSpec {
    fn from(s: TransformSpec) -> Self {
        Self {
            angle_deg: s.angle_deg,
            scale_x: s.scale_x,
            scale_y: s.scale_y,
            dx: s.dx,
            dy: s.dy,
            ..Self::default()
        }
    }
}

/// A smart-object placement transform in document coordinates.
#[derive(Debug, Clone, Copy)]
pub struct SmartPlacement {
    pub matrix: [[f64; 3]; 3],
}

impl Default for SmartPlacement {
    fn default() -> Self {
        Self { matrix: identity() }
    }
}

fn identity() -> [[f64; 3]; 3] {
    [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
}

fn mat_mul(a: [[f64; 3]; 3], b: [[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut o = [[0.0; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            for k in 0..3 {
                o[i][j] += a[i][k] * b[k][j];
            }
        }
    }
    o
}

#[allow(clippy::needless_range_loop)]
fn solve(mut a: Vec<Vec<f64>>, mut b: Vec<f64>) -> Option<Vec<f64>> {
    let n = b.len();
    for col in 0..n {
        let mut pivot = col;
        for r in (col + 1)..n {
            if a[r][col].abs() > a[pivot][col].abs() {
                pivot = r;
            }
        }
        if a[pivot][col].abs() < 1e-12 {
            return None;
        }
        if pivot != col {
            a.swap(pivot, col);
            b.swap(pivot, col);
        }
        let d = a[col][col];
        for c in col..n {
            a[col][c] /= d;
        }
        b[col] /= d;
        for r in 0..n {
            if r == col {
                continue;
            }
            let f = a[r][col];
            if f.abs() < 1e-15 {
                continue;
            }
            for c in col..n {
                a[r][c] -= f * a[col][c];
            }
            b[r] -= f * b[col];
        }
    }
    Some(b)
}

#[allow(clippy::needless_range_loop)]
fn inverse(m: [[f64; 3]; 3]) -> Option<[[f64; 3]; 3]> {
    let mut inv = [[0.0; 3]; 3];
    for col in 0..3 {
        let rows = vec![
            vec![m[0][0], m[0][1], m[0][2]],
            vec![m[1][0], m[1][1], m[1][2]],
            vec![m[2][0], m[2][1], m[2][2]],
        ];
        let rhs = vec![
            if col == 0 { 1.0 } else { 0.0 },
            if col == 1 { 1.0 } else { 0.0 },
            if col == 2 { 1.0 } else { 0.0 },
        ];
        let x = solve(rows, rhs)?;
        for r in 0..3 {
            inv[r][col] = x[r];
        }
    }
    Some(inv)
}

fn homography(src: [[f64; 2]; 4], dst: [[f64; 2]; 4]) -> Option<[[f64; 3]; 3]> {
    let mut a = Vec::with_capacity(8);
    let mut b = Vec::with_capacity(8);
    for i in 0..4 {
        let (x, y) = (src[i][0], src[i][1]);
        let (u, v) = (dst[i][0], dst[i][1]);
        a.push(vec![x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y]);
        b.push(u);
        a.push(vec![0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y]);
        b.push(v);
    }
    let h = solve(a, b)?;
    Some([[h[0], h[1], h[2]], [h[3], h[4], h[5]], [h[6], h[7], 1.0]])
}

fn apply_h(h: [[f64; 3]; 3], p: [f64; 2]) -> [f64; 2] {
    let w = h[2][0] * p[0] + h[2][1] * p[1] + h[2][2];
    if w.abs() < 1e-9 {
        return p;
    }
    [
        (h[0][0] * p[0] + h[0][1] * p[1] + h[0][2]) / w,
        (h[1][0] * p[0] + h[1][1] * p[1] + h[1][2]) / w,
    ]
}

fn base_forward(p: [f64; 2], rx: f64, ry: f64, s: &FullTransformSpec) -> [f64; 2] {
    let u0 = p[0] - rx;
    let v0 = p[1] - ry;
    let sx = if s.scale_x.abs() < 1e-9 {
        1e-4
    } else {
        s.scale_x
    };
    let sy = if s.scale_y.abs() < 1e-9 {
        1e-4
    } else {
        s.scale_y
    };
    let mut u = (u0 + s.skew_x * v0) * sx;
    let mut v = (v0 + s.skew_y * u0) * sy;
    let rad = s.angle_deg * std::f64::consts::PI / 180.0;
    let (cos, sin) = (rad.cos(), rad.sin());
    let r = u * cos - v * sin;
    v = u * sin + v * cos;
    u = r;
    [rx + u + s.dx, ry + v + s.dy]
}

#[allow(clippy::needless_range_loop)]
fn spec_matrix(s: &FullTransformSpec, bb: Rect) -> [[f64; 3]; 3] {
    let rx = bb.x as f64 + bb.w as f64 * s.reference[0].clamp(0.0, 1.0);
    let ry = bb.y as f64 + bb.h as f64 * s.reference[1].clamp(0.0, 1.0);
    let src = [
        [bb.x as f64, bb.y as f64],
        [(bb.x + bb.w) as f64, bb.y as f64],
        [(bb.x + bb.w) as f64, (bb.y + bb.h) as f64],
        [bb.x as f64, (bb.y + bb.h) as f64],
    ];
    let cx = bb.x as f64 + bb.w as f64 / 2.0;
    let cy = bb.y as f64 + bb.h as f64 / 2.0;
    let mut dst = src.map(|p| base_forward(p, rx, ry, s));
    for i in 0..4 {
        dst[i][0] += (dst[i][0] - cx) * s.perspective[i];
        dst[i][1] += (dst[i][1] - cy) * s.perspective[i];
    }
    homography(src, dst).unwrap_or_else(|| {
        // A degenerate quad means the transform collapsed; use a translation
        // matrix so the caller still gets a deterministic result.
        let mut m = identity();
        m[0][2] = s.dx;
        m[1][2] = s.dy;
        m
    })
}

fn warp_offset(s: &FullTransformSpec, sx: f64, sy: f64, bb: Rect) -> [f64; 2] {
    if !s.warp.enabled || s.warp.grid < 2 || s.warp.offsets.len() < s.warp.grid * s.warp.grid {
        return [0.0, 0.0];
    }
    let g = s.warp.grid;
    let u = ((sx - bb.x as f64) / bb.w as f64).clamp(0.0, 1.0) * (g - 1) as f64;
    let v = ((sy - bb.y as f64) / bb.h as f64).clamp(0.0, 1.0) * (g - 1) as f64;
    let x0 = u.floor() as usize;
    let y0 = v.floor() as usize;
    let x1 = (x0 + 1).min(g - 1);
    let y1 = (y0 + 1).min(g - 1);
    let fx = u - x0 as f64;
    let fy = v - y0 as f64;
    let at = |gx: usize, gy: usize| s.warp.offsets[gy * g + gx];
    let a = at(x0, y0);
    let b = at(x1, y0);
    let c = at(x0, y1);
    let d = at(x1, y1);
    [
        (a[0] * (1.0 - fx) + b[0] * fx) * (1.0 - fy) + (c[0] * (1.0 - fx) + d[0] * fx) * fy,
        (a[1] * (1.0 - fx) + b[1] * fx) * (1.0 - fy) + (c[1] * (1.0 - fx) + d[1] * fx) * fy,
    ]
}

/// Transform a grid area in place with the full transform.
pub fn transform_grid_full(grid: &mut TileGrid, s: &FullTransformSpec, area: Option<Rect>) {
    let Some(bb) = area.or_else(|| grid_bbox(grid)) else {
        return;
    };
    if bb.w < 1 || bb.h < 1 {
        return;
    }
    let mut src = vec![0u8; (bb.w * bb.h * 4) as usize];
    if grid.read_rect(bb.x, bb.y, bb.w, bb.h, &mut src).is_err() {
        return;
    }
    let h = spec_matrix(s, bb);
    let Some(inv) = inverse(h) else { return };
    let corners = [
        [bb.x as f64, bb.y as f64],
        [(bb.x + bb.w) as f64, bb.y as f64],
        [(bb.x + bb.w) as f64, (bb.y + bb.h) as f64],
        [bb.x as f64, (bb.y + bb.h) as f64],
    ];
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    let mut warp_max = 0.0f64;
    if s.warp.enabled {
        for o in &s.warp.offsets {
            warp_max = warp_max.max(o[0].abs()).max(o[1].abs());
        }
    }
    for p in corners {
        let q = apply_h(h, p);
        min_x = min_x.min(q[0] - warp_max);
        max_x = max_x.max(q[0] + warp_max);
        min_y = min_y.min(q[1] - warp_max);
        max_y = max_y.max(q[1] + warp_max);
    }
    let x0 = min_x.floor().max(0.0) as i64;
    let y0 = min_y.floor().max(0.0) as i64;
    let x1 = max_x.ceil().min(grid.width() as f64) as i64;
    let y1 = max_y.ceil().min(grid.height() as f64) as i64;
    grid.fill_rect(bb.x, bb.y, bb.w, bb.h, [0, 0, 0, 0]);
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let dw = x1 - x0;
    let dh = y1 - y0;
    let mut out = vec![0u8; (dw * dh * 4) as usize];
    let mut smp = empty_sample();
    for py in 0..dh {
        for px in 0..dw {
            let d = apply_h(
                inv,
                [x0 as f64 + px as f64 + 0.5, y0 as f64 + py as f64 + 0.5],
            );
            let w = warp_offset(s, d[0], d[1], bb);
            let fx = d[0] + w[0] - bb.x as f64 - 0.5;
            let fy = d[1] + w[1] - bb.y as f64 - 0.5;
            sample_premul(&src, bb.w as usize, bb.h as usize, fx, fy, &mut smp, false);
            let o = ((py * dw + px) * 4) as usize;
            if smp.a > 0.0 {
                let rgb = straight_rgb(&smp);
                out[o] = to_u8_clamped(rgb[0]);
                out[o + 1] = to_u8_clamped(rgb[1]);
                out[o + 2] = to_u8_clamped(rgb[2]);
            }
            out[o + 3] = to_u8_clamped(smp.a * 255.0);
        }
    }
    let _ = grid.write_rect(x0, y0, dw, dh, &out);
}

/// Full transform of a pixel layer (and its mask) in place.
pub fn transform_layer_full(layer: &mut Layer, s: &FullTransformSpec) {
    let Some(bb) = grid_bbox(&layer.grid) else {
        return;
    };
    let affine_only = s.skew_x == 0.0
        && s.skew_y == 0.0
        && s.perspective.iter().all(|v| *v == 0.0)
        && !s.warp.enabled;
    if let Some(recipe) = layer.text_data.as_ref() {
        if affine_only {
            let centre = (
                bb.x as f64 + bb.w as f64 / 2.0,
                bb.y as f64 + bb.h as f64 / 2.0,
            );
            layer.text_data = recipe_after_transform(
                recipe,
                s.angle_deg,
                s.scale_x,
                s.scale_y,
                s.dx,
                s.dy,
                Some(centre),
            );
        } else {
            layer.text_data = None;
        }
    }
    transform_grid_full(&mut layer.grid, s, Some(bb));
    if let Some(mask) = layer.mask.as_mut() {
        transform_grid_full(mask, s, Some(bb));
    }
}

fn over(dst: &mut [u8], src: &[u8]) {
    for px in dst.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
        let (d, s) = px;
        let sa = s[3] as f64 / 255.0;
        let da = d[3] as f64 / 255.0;
        let oa = sa + da * (1.0 - sa);
        if oa == 0.0 {
            d.fill(0);
            continue;
        }
        let w = (1.0 - sa) * da;
        for c in 0..3 {
            d[c] = to_u8_clamped((sa * s[c] as f64 + w * d[c] as f64) / oa);
        }
        d[3] = to_u8_clamped(oa * 255.0);
    }
}

/// Transform the selected contents of a layer as one operation.
/// Unselected pixels are unchanged; the selection moves with the content.
pub fn transform_selection(
    layer: &mut Layer,
    selection: &mut SelectionMask,
    s: &FullTransformSpec,
) -> Result<(), String> {
    let bb = selection
        .bbox()
        .ok_or_else(|| "transform_selection: empty selection".to_string())?;
    let w = layer.grid.width() as i64;
    let h = layer.grid.height() as i64;
    let mut cut = TileGrid::new(w, h).map_err(|e| e.to_string())?;
    let mut sel_grid = TileGrid::new(w, h).map_err(|e| e.to_string())?;
    let mut raw = vec![0u8; (bb.w * bb.h * 4) as usize];
    layer.grid.read_rect(bb.x, bb.y, bb.w, bb.h, &mut raw)?;
    for y in 0..bb.h {
        for x in 0..bb.w {
            let a = selection.alpha_at(bb.x + x, bb.y + y) as f64 / 255.0;
            let o = ((y * bb.w + x) * 4) as usize;
            raw[o + 3] = to_u8_clamped(raw[o + 3] as f64 * a);
        }
    }
    cut.write_rect(bb.x, bb.y, bb.w, bb.h, &raw)?;
    let mut sel_raw = vec![0u8; (bb.w * bb.h * 4) as usize];
    for y in 0..bb.h {
        for x in 0..bb.w {
            let o = ((y * bb.w + x) * 4) as usize;
            sel_raw[o + 3] = selection.alpha_at(bb.x + x, bb.y + y);
        }
    }
    sel_grid.write_rect(bb.x, bb.y, bb.w, bb.h, &sel_raw)?;
    transform_grid_full(&mut cut, s, Some(bb));
    transform_grid_full(&mut sel_grid, s, Some(bb));
    // Remove the selected contents from the original layer.
    let mut base = vec![0u8; (bb.w * bb.h * 4) as usize];
    layer.grid.read_rect(bb.x, bb.y, bb.w, bb.h, &mut base)?;
    for y in 0..bb.h {
        for x in 0..bb.w {
            let keep = 1.0 - selection.alpha_at(bb.x + x, bb.y + y) as f64 / 255.0;
            let o = ((y * bb.w + x) * 4) as usize;
            base[o + 3] = to_u8_clamped(base[o + 3] as f64 * keep);
        }
    }
    layer.grid.write_rect(bb.x, bb.y, bb.w, bb.h, &base)?;
    let Some(touched) = grid_bbox(&cut) else {
        return Ok(());
    };
    let tw = touched.w.min(w - touched.x);
    let th = touched.h.min(h - touched.y);
    if tw < 1 || th < 1 {
        return Ok(());
    }
    let mut dest = vec![0u8; (tw * th * 4) as usize];
    let mut src = vec![0u8; (tw * th * 4) as usize];
    layer
        .grid
        .read_rect(touched.x, touched.y, tw, th, &mut dest)?;
    cut.read_rect(touched.x, touched.y, tw, th, &mut src)?;
    over(&mut dest, &src);
    layer.grid.write_rect(touched.x, touched.y, tw, th, &dest)?;
    // Move the selection mask with the transformed pixels.
    for y in bb.y..(bb.y + bb.h) {
        for x in bb.x..(bb.x + bb.w) {
            selection.set_alpha(x, y, 0);
        }
    }
    let mut moved = vec![0u8; (tw * th * 4) as usize];
    sel_grid.read_rect(touched.x, touched.y, tw, th, &mut moved)?;
    for y in 0..th {
        for x in 0..tw {
            let a = moved[((y * tw + x) * 4 + 3) as usize];
            if a > 0 {
                selection.set_alpha(touched.x + x, touched.y + y, a);
            }
        }
    }
    Ok(())
}

/// Compose a full transform onto a smart-object placement. The source pixels
/// are never resampled by this operation.
pub fn transform_smart_placement(
    current: SmartPlacement,
    s: &FullTransformSpec,
    footprint: Rect,
) -> SmartPlacement {
    let m = spec_matrix(s, footprint);
    SmartPlacement {
        matrix: mat_mul(m, current.matrix),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;

    fn pixel(grid: &TileGrid, x: i64, y: i64) -> [u8; 4] {
        let mut p = [0u8; 4];
        let _ = grid.read_rect(x, y, 1, 1, &mut p);
        p
    }

    fn opaque_bbox(grid: &TileGrid) -> Option<Rect> {
        let mut min_x = i64::MAX;
        let mut min_y = i64::MAX;
        let mut max_x = -1;
        let mut max_y = -1;
        for y in 0..grid.height() as i64 {
            for x in 0..grid.width() as i64 {
                if pixel(grid, x, y)[3] == 0 {
                    continue;
                }
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            }
        }
        (max_x >= 0).then_some(Rect {
            x: min_x,
            y: min_y,
            w: max_x - min_x + 1,
            h: max_y - min_y + 1,
        })
    }

    #[test]
    fn skew_shifts_the_top_row() {
        let mut g = TileGrid::new(16, 16).unwrap();
        g.fill_rect(4, 4, 4, 4, [255, 0, 0, 255]);
        let s = FullTransformSpec {
            skew_x: 0.5,
            ..Default::default()
        };
        transform_grid_full(&mut g, &s, None);
        assert!(pixel(&g, 4, 4)[3] > 0);
        assert!(pixel(&g, 6, 4)[3] > 0);
        assert_eq!(pixel(&g, 5, 10)[3], 0);
    }

    #[test]
    fn perspective_changes_the_output() {
        let mut plain = TileGrid::new(24, 24).unwrap();
        let mut shaped = TileGrid::new(24, 24).unwrap();
        plain.fill_rect(4, 4, 12, 12, [0, 255, 0, 255]);
        shaped.fill_rect(4, 4, 12, 12, [0, 255, 0, 255]);
        let mut s = FullTransformSpec::default();
        transform_grid_full(&mut plain, &s, None);
        s.perspective = [0.5, -0.2, 0.1, -0.1];
        transform_grid_full(&mut shaped, &s, None);
        assert_ne!(opaque_bbox(&plain), opaque_bbox(&shaped));
    }

    #[test]
    fn warp_offset_moves_a_pixel() {
        let mut g = TileGrid::new(16, 16).unwrap();
        g.fill_rect(4, 4, 4, 4, [0, 0, 255, 255]);
        let mut s = FullTransformSpec::default();
        s.warp.enabled = true;
        s.warp.grid = 2;
        s.warp.offsets = vec![[0.0, 0.0], [3.0, 0.0], [0.0, 0.0], [3.0, 0.0]];
        transform_grid_full(&mut g, &s, None);
        assert!(pixel(&g, 4, 5)[3] > 0);
        assert_eq!(pixel(&g, 7, 5), [0, 0, 0, 0]);
    }

    #[test]
    fn selection_transform_moves_contents_and_selection() {
        let mut doc = Document::new(16, 16).unwrap();
        let id = doc.add_layer("L");
        doc.find_mut(id)
            .unwrap()
            .grid
            .fill_rect(2, 2, 16, 16, [255, 0, 0, 255]);
        let mut sel = SelectionMask::new(16, 16);
        sel.select_rect(2.0, 2.0, 4.0, 4.0);
        let s = FullTransformSpec {
            dx: 5.0,
            ..Default::default()
        };
        let layer = doc.find_mut(id).unwrap();
        transform_selection(layer, &mut sel, &s).unwrap();
        assert_eq!(pixel(&layer.grid, 2, 3), [0, 0, 0, 0]);
        assert!(pixel(&layer.grid, 7, 3)[3] > 0);
        assert_eq!(sel.alpha_at(2, 3), 0);
        assert!(sel.alpha_at(7, 3) > 0);
    }

    #[test]
    fn smart_placement_composes_translation() {
        let s = FullTransformSpec {
            dx: 4.0,
            dy: 2.0,
            ..Default::default()
        };
        let p = transform_smart_placement(
            SmartPlacement::default(),
            &s,
            Rect {
                x: 0,
                y: 0,
                w: 10,
                h: 10,
            },
        );
        assert_eq!(p.matrix[0][2], 4.0);
        assert_eq!(p.matrix[1][2], 2.0);
    }
}
