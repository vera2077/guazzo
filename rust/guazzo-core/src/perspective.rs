//! Perspective Crop: map a quadrilateral onto an axis-aligned rectangle.
//! Port of `src/engine/perspective.ts`.
//!
//! Sampling runs backwards (destination -> source) with premultiplied bilinear
//! filtering, so transparent neighbours cannot bleed black halos and no output
//! pixel is left unwritten.

use crate::document::{mask_at, Document, Layer, LayerKind};
use crate::jsmath::{js_round, to_u8_clamped};
use crate::tile::TileGrid;
use crate::TILE;

pub type Quad = [[f64; 2]; 4];

#[derive(Debug, Clone, Copy)]
pub struct Homography {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub e: f64,
    pub f: f64,
    pub g: f64,
    pub h: f64,
}

/// Unit square -> quad projective map (Heckbert's closed form).
pub fn square_to_quad(q: Quad) -> Result<Homography, String> {
    let [[x0, y0], [x1, y1], [x2, y2], [x3, y3]] = q;
    let dx1 = x1 - x2;
    let dx2 = x3 - x2;
    let dx3 = x0 - x1 + x2 - x3;
    let dy1 = y1 - y2;
    let dy2 = y3 - y2;
    let dy3 = y0 - y1 + y2 - y3;
    let mut g = 0.0;
    let mut h = 0.0;
    if dx3 != 0.0 || dy3 != 0.0 {
        let det = dx1 * dy2 - dx2 * dy1;
        if det == 0.0 {
            return Err("perspective: the crop corners are collinear".into());
        }
        g = (dx3 * dy2 - dx2 * dy3) / det;
        h = (dx1 * dy3 - dx3 * dy1) / det;
    }
    Ok(Homography {
        a: x1 - x0 + g * x1,
        b: x3 - x0 + h * x3,
        c: x0,
        d: y1 - y0 + g * y1,
        e: y3 - y0 + h * y3,
        f: y0,
        g,
        h,
    })
}

pub fn map_point(m: &Homography, u: f64, v: f64) -> [f64; 2] {
    let w = m.g * u + m.h * v + 1.0;
    [(m.a * u + m.b * v + m.c) / w, (m.d * u + m.e * v + m.f) / w]
}

pub fn map_point_into(m: &Homography, u: f64, v: f64, out: &mut [f64; 2]) {
    let w = m.g * u + m.h * v + 1.0;
    out[0] = (m.a * u + m.b * v + m.c) / w;
    out[1] = (m.d * u + m.e * v + m.f) / w;
}

/// Axis-aligned size of the quad's bounding box, in whole pixels.
pub fn quad_size(q: &Quad) -> (i64, i64) {
    let min_x = q.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min);
    let max_x = q.iter().map(|p| p[0]).fold(f64::NEG_INFINITY, f64::max);
    let min_y = q.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min);
    let max_y = q.iter().map(|p| p[1]).fold(f64::NEG_INFINITY, f64::max);
    (
        (js_round(max_x - min_x) as i64).max(1),
        (js_round(max_y - min_y) as i64).max(1),
    )
}

/// Premultiplied bilinear sample of a straight-RGBA byte buffer. The returned
/// alpha is divided by the covered footprint so a partially-covered edge does
/// not read as full strength.
fn sample_perspective(px: &[u8], w: i64, h: i64, x: f64, y: f64, out: &mut [f64; 4]) {
    let x0 = x.floor() as i64;
    let y0 = y.floor() as i64;
    let fx = x - x0 as f64;
    let fy = y - y0 as f64;
    let mut r = 0.0;
    let mut g = 0.0;
    let mut b = 0.0;
    let mut a = 0.0;
    let mut wsum = 0.0;
    for dy in 0..=1 {
        for dx in 0..=1 {
            let wt = if dx == 1 { fx } else { 1.0 - fx } * if dy == 1 { fy } else { 1.0 - fy };
            if wt <= 0.0 {
                continue;
            }
            let sx = (x0 + dx).clamp(0, w - 1);
            let sy = (y0 + dy).clamp(0, h - 1);
            let i = ((sy * w + sx) * 4) as usize;
            let sa = px.get(i + 3).copied().unwrap_or(0) as f64 / 255.0;
            r += px.get(i).copied().unwrap_or(0) as f64 * sa * wt;
            g += px.get(i + 1).copied().unwrap_or(0) as f64 * sa * wt;
            b += px.get(i + 2).copied().unwrap_or(0) as f64 * sa * wt;
            a += sa * wt;
            wsum += wt;
        }
    }
    out[0] = if a > 0.0 { r / a } else { 0.0 };
    out[1] = if a > 0.0 { g / a } else { 0.0 };
    out[2] = if a > 0.0 { b / a } else { 0.0 };
    out[3] = if wsum > 0.0 { a / wsum * 255.0 } else { 0.0 };
}

pub struct PerspectiveResult {
    pub doc: Document,
    pub w: i64,
    pub h: i64,
}

#[allow(clippy::too_many_arguments)] // mirrors the recursive walker's explicit state
fn warp_layers(
    src: &[Layer],
    w: i64,
    h: i64,
    map: &Homography,
    min_x: f64,
    min_y: f64,
    sx: i64,
    sy: i64,
    out: &mut Vec<Layer>,
) -> Result<(), String> {
    for layer in src {
        let mut nl = layer.clone();
        nl.text_data = None;
        nl.grid = TileGrid::new(w, h).map_err(|e| e.to_string())?;

        if layer.kind == LayerKind::Pixel {
            // Bounding box of the source content, expanded by one pixel for the
            // bilinear fringe.
            let Some(bb) = crate::transform::grid_bbox(&layer.grid) else {
                out.push(nl);
                continue;
            };
            let bx = (bb.x - 1).max(0);
            let by = (bb.y - 1).max(0);
            let bxe = (bb.x + bb.w + 1).min(sx);
            let bye = (bb.y + bb.h + 1).min(sy);
            let bw = (bxe - bx).max(0);
            let bh = (bye - by).max(0);
            if bw > 0 && bh > 0 {
                let mut raw = vec![0u8; (bw * bh * 4) as usize];
                layer.grid.read_rect(bx, by, bw, bh, &mut raw)?;
                let mut dst = vec![0u8; (w * h * 4) as usize];
                let mut tmp = [0f64; 4];
                for y in 0..h {
                    let v = (y as f64 + 0.5) / h as f64;
                    for x in 0..w {
                        let u = (x as f64 + 0.5) / w as f64;
                        let p = map_point(map, u, v);
                        let gx = p[0] + min_x;
                        let gy = p[1] + min_y;
                        if !gx.is_finite() || !gy.is_finite() {
                            continue;
                        }
                        if gx < -1.0 || gy < -1.0 || gx > sx as f64 || gy > sy as f64 {
                            continue;
                        }
                        if gx < (bx - 2) as f64
                            || gy < (by - 2) as f64
                            || gx > (bx + bw + 1) as f64
                            || gy > (by + bh + 1) as f64
                        {
                            continue;
                        }
                        sample_perspective(
                            &raw,
                            bw,
                            bh,
                            gx - bx as f64 - 0.5,
                            gy - by as f64 - 0.5,
                            &mut tmp,
                        );
                        let i = ((y * w + x) * 4) as usize;
                        dst[i] = to_u8_clamped(tmp[0]);
                        dst[i + 1] = to_u8_clamped(tmp[1]);
                        dst[i + 2] = to_u8_clamped(tmp[2]);
                        dst[i + 3] = to_u8_clamped(tmp[3]);
                    }
                }
                nl.grid.write_rect(0, 0, w, h, &dst)?;
            }
        }

        if let Some(src_mask) = &layer.mask {
            let mut nm = TileGrid::new(w, h).map_err(|e| e.to_string())?;
            let hide = layer.mask_hide == Some(true);
            let neutral = if hide { 0 } else { 255 };
            for y in 0..h {
                let v = (y as f64 + 0.5) / h as f64;
                for x in 0..w {
                    let u = (x as f64 + 0.5) / w as f64;
                    let p = map_point(map, u, v);
                    if !p[0].is_finite() || !p[1].is_finite() {
                        continue;
                    }
                    let gx = js_round(p[0] + min_x) as i64;
                    let gy = js_round(p[1] + min_y) as i64;
                    if gx < 0 || gy < 0 || gx >= sx || gy >= sy {
                        continue;
                    }
                    let cov = mask_at(Some(src_mask), gx, gy, neutral);
                    if cov == neutral {
                        continue;
                    }
                    // A fresh tile is all zeros, i.e. "reveal"; under hide
                    // polarity one visible pixel would reveal its whole tile.
                    if hide {
                        let tx = x.div_euclid(TILE as i64);
                        let ty = y.div_euclid(TILE as i64);
                        if nm.tile(tx, ty, false).is_none() {
                            if let Some(seeded) = nm.tile(tx, ty, true) {
                                seeded.data.fill(255);
                                seeded.version = seeded.version.wrapping_add(1);
                            }
                        }
                    }
                    nm.write_rect(x, y, 1, 1, &[255 - cov, 0, 0, 0])?;
                }
            }
            nl.mask = Some(nm);
        }

        let mut children = Vec::new();
        warp_layers(
            &layer.children,
            w,
            h,
            map,
            min_x,
            min_y,
            sx,
            sy,
            &mut children,
        )?;
        nl.children = children;
        out.push(nl);
    }
    Ok(())
}

/// Project `quad` (document coordinates, clockwise from top-left) onto a
/// `out_w x out_h` rectangle and return a NEW document with the same layers.
pub fn perspective_crop(
    src: &Document,
    quad: Quad,
    out_w: i64,
    out_h: i64,
) -> Result<PerspectiveResult, String> {
    let w = js_round(out_w as f64).max(1.0) as i64;
    let h = js_round(out_h as f64).max(1.0) as i64;
    let min_x = quad.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min);
    let min_y = quad.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min);
    let shifted: Quad = [
        [quad[0][0] - min_x, quad[0][1] - min_y],
        [quad[1][0] - min_x, quad[1][1] - min_y],
        [quad[2][0] - min_x, quad[2][1] - min_y],
        [quad[3][0] - min_x, quad[3][1] - min_y],
    ];
    let map = square_to_quad(shifted)?;
    let doc = Document::new(w, h).map_err(|e| e.to_string())?;
    let mut layers = Vec::new();
    warp_layers(
        &src.layers,
        w,
        h,
        &map,
        min_x,
        min_y,
        src.width,
        src.height,
        &mut layers,
    )?;
    let mut doc = doc;
    doc.layers = layers;
    Ok(PerspectiveResult { doc, w, h })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc_with(f: impl Fn(i64, i64) -> [u8; 4]) -> Document {
        let mut doc = Document::new(8, 8).unwrap();
        let id = doc.add_layer("BG");
        let layer = doc.find_mut(id).unwrap();
        let mut px = vec![0u8; 8 * 8 * 4];
        for y in 0..8 {
            for x in 0..8 {
                let i = ((y * 8 + x) * 4) as usize;
                px[i..i + 4].copy_from_slice(&f(x, y));
            }
        }
        layer.grid.write_rect(0, 0, 8, 8, &px).unwrap();
        doc
    }

    fn at(doc: &Document, x: i64, y: i64) -> [u8; 4] {
        let mut out = [0u8; 4];
        doc.layers[0].grid.read_rect(x, y, 1, 1, &mut out).unwrap();
        out
    }

    fn near(a: [f64; 2], b: [f64; 2]) {
        assert!(
            (a[0] - b[0]).abs() < 1e-6 && (a[1] - b[1]).abs() < 1e-6,
            "{a:?} != {b:?}"
        );
    }

    #[test]
    fn square_maps_corners_onto_the_quad() {
        let q = [[10.0, 20.0], [90.0, 12.0], [95.0, 80.0], [8.0, 70.0]];
        let m = square_to_quad(q).unwrap();
        near(map_point(&m, 0.0, 0.0), q[0]);
        near(map_point(&m, 1.0, 0.0), q[1]);
        near(map_point(&m, 1.0, 1.0), q[2]);
        near(map_point(&m, 0.0, 1.0), q[3]);
    }

    #[test]
    fn a_rectangle_is_affine() {
        let m = square_to_quad([[0.0, 0.0], [40.0, 0.0], [40.0, 20.0], [0.0, 20.0]]).unwrap();
        assert_eq!((m.g * 1e9).round() / 1e9, 0.0);
        assert_eq!((m.h * 1e9).round() / 1e9, 0.0);
        let p = map_point(&m, 0.5, 0.5);
        assert_eq!([p[0].round(), p[1].round()], [20.0, 10.0]);
    }

    #[test]
    fn collinear_corners_are_refused() {
        let err = square_to_quad([[0.0, 0.0], [1.0, 0.0], [2.0, 0.0], [3.0, 0.0]]).unwrap_err();
        assert!(err.contains("collinear"), "{err}");
    }

    #[test]
    fn quad_size_is_the_bounding_box() {
        assert_eq!(
            quad_size(&[[2.0, 3.0], [10.0, 1.0], [12.0, 9.0], [4.0, 11.0]]),
            (10, 10)
        );
    }

    #[test]
    fn a_rectangular_quad_warped_to_the_same_size_reproduces_pixels() {
        let doc = doc_with(|x, y| [(x * 30) as u8, (y * 30) as u8, 40, 255]);
        let out =
            perspective_crop(&doc, [[0.0, 0.0], [8.0, 0.0], [8.0, 8.0], [0.0, 8.0]], 8, 8).unwrap();
        assert_eq!(at(&out.doc, 0, 0), [0, 0, 40, 255]);
        assert_eq!(at(&out.doc, 7, 7), [210, 210, 40, 255]);
        assert_eq!(at(&out.doc, 3, 5), [90, 150, 40, 255]);
    }

    #[test]
    fn warping_a_quarter_expands_to_the_full_output() {
        let doc = doc_with(|x, y| [(x * 10) as u8, (y * 10) as u8, 0, 255]);
        let out =
            perspective_crop(&doc, [[4.0, 4.0], [8.0, 4.0], [8.0, 8.0], [4.0, 8.0]], 8, 8).unwrap();
        let first = at(&out.doc, 0, 0);
        assert!(
            first[0] >= 36 && first[0] <= 42,
            "expected ~38, got {first:?}"
        );
        let last = at(&out.doc, 7, 7);
        assert!(last[0] >= 70 && last[0] <= 80, "expected ~75, got {last:?}");
    }

    #[test]
    fn non_pixel_recipes_and_layer_metadata_survive() {
        let mut doc = Document::new(8, 8).unwrap();
        let id = doc.add_layer("BG");
        doc.find_mut(id)
            .unwrap()
            .grid
            .write_rect(0, 0, 8, 8, &[255u8; 8 * 8 * 4])
            .unwrap();
        let adj = doc.add_adjust_layer(serde_json::json!({ "kind": "levels" }));
        doc.find_mut(adj).unwrap().opacity = 0.4;
        let out =
            perspective_crop(&doc, [[0.0, 0.0], [8.0, 0.0], [8.0, 8.0], [0.0, 8.0]], 4, 4).unwrap();
        let back = &out.doc.layers[1];
        assert_eq!(back.kind, LayerKind::Adjust);
        assert_eq!(back.opacity, 0.4);
        assert_eq!(back.adjust.as_ref().unwrap()["kind"], "levels");
    }

    #[test]
    fn transparent_source_stays_transparent() {
        let doc = doc_with(|x, _| {
            if x < 4 {
                [200, 0, 0, 255]
            } else {
                [0, 0, 0, 0]
            }
        });
        let out =
            perspective_crop(&doc, [[0.0, 0.0], [4.0, 0.0], [4.0, 8.0], [0.0, 8.0]], 4, 4).unwrap();
        let solid = at(&out.doc, 0, 0);
        assert!(
            solid[3] > 200,
            "opaque edge should stay opaque, alpha={}",
            solid[3]
        );
        assert!(solid[0] > 150, "and keep its colour, got {solid:?}");
        let edge = at(&out.doc, 3, 3);
        assert!(edge[0] > 150, "right edge still opaque-ish, got {edge:?}");
    }

    #[test]
    fn a_wide_warp_writes_every_row() {
        let w = 200i64;
        let h = 140i64;
        let mut doc = Document::new(w, h).unwrap();
        let id = doc.add_layer("BG");
        let layer = doc.find_mut(id).unwrap();
        let mut px = vec![0u8; (w * h * 4) as usize];
        for i in 0..(w * h) as usize {
            px[i * 4] = 200;
            px[i * 4 + 1] = 40;
            px[i * 4 + 2] = 30;
            px[i * 4 + 3] = 255;
        }
        layer.grid.write_rect(0, 0, w, h, &px).unwrap();
        let out = perspective_crop(
            &doc,
            [[10.0, 10.0], [190.0, 10.0], [190.0, 130.0], [10.0, 130.0]],
            180,
            120,
        )
        .unwrap();
        assert_eq!((out.doc.width, out.doc.height), (180, 120));
        let dst = &out.doc.layers[0].grid;
        for y in [1, 63, 64, 119] {
            let mut b = [0u8; 4];
            dst.read_rect(90, y, 1, 1, &mut b).unwrap();
            assert!(
                b[3] == 255 && b[0] > 150,
                "row {y} should carry colour, got {b:?}"
            );
        }
    }
}
