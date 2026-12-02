//! Free Transform: affine rotate/scale/translate of a whole layer with
//! bilinear sampling. Port of `src/engine/transform.ts`.

use crate::document::Layer;
use crate::jsmath::to_u8_clamped;
use crate::mask::Rect;
use crate::sample::{empty_sample, sample_premul, straight_rgb};
use crate::textmap::recipe_after_transform;
use crate::tile::TileGrid;
use crate::TILE;

#[derive(Debug, Clone, Copy)]
pub struct TransformSpec {
    pub angle_deg: f64,
    pub scale_x: f64,
    pub scale_y: f64,
    pub dx: f64,
    pub dy: f64,
}

/// Bounding box (doc coords) covering all ALLOCATED tiles, clipped to grid.
pub fn grid_bbox(grid: &TileGrid) -> Option<Rect> {
    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    grid.for_each_tile_ref(|_t, tx, ty| {
        min_x = min_x.min((tx * TILE as i64) as f64);
        min_y = min_y.min((ty * TILE as i64) as f64);
        max_x = max_x.max(((tx + 1) * TILE as i64).min(grid.width() as i64) as f64);
        max_y = max_y.max(((ty + 1) * TILE as i64).min(grid.height() as i64) as f64);
    });
    if min_x == f64::INFINITY {
        return None;
    }
    Some(Rect {
        x: min_x as i64,
        y: min_y as i64,
        w: (max_x - min_x) as i64,
        h: (max_y - min_y) as i64,
    })
}

/// Apply a transform to the layer IN PLACE, pixels and mask.
pub fn transform_layer(layer: &mut Layer, s: &TransformSpec) {
    // The recipe's centre is the ORIGINAL content bbox centre, so capture it
    // before the grid moves. Rotation/mirror drops the recipe (AP5).
    if let Some(recipe) = layer.text_data.as_ref() {
        let centre = grid_bbox(&layer.grid)
            .map(|b| (b.x as f64 + b.w as f64 / 2.0, b.y as f64 + b.h as f64 / 2.0));
        layer.text_data = recipe_after_transform(
            recipe,
            s.angle_deg,
            s.scale_x,
            s.scale_y,
            s.dx,
            s.dy,
            centre,
        );
    }
    transform_grid(&mut layer.grid, s);
    if let Some(mask) = layer.mask.as_mut() {
        transform_grid(mask, s);
    }
}

/// Transform one grid in place (shared by pixel grids and masks).
pub fn transform_grid(grid: &mut TileGrid, s: &TransformSpec) {
    let Some(bb) = grid_bbox(grid) else { return };
    if bb.w < 1 || bb.h < 1 {
        return;
    }
    let mut src = vec![0u8; (bb.w * bb.h * 4) as usize];
    if grid.read_rect(bb.x, bb.y, bb.w, bb.h, &mut src).is_err() {
        return;
    }
    let rad = s.angle_deg * std::f64::consts::PI / 180.0;
    let (cos, sin) = (rad.cos(), rad.sin());
    let cx = bb.x as f64 + bb.w as f64 / 2.0;
    let cy = bb.y as f64 + bb.h as f64 / 2.0;
    let sx = if s.scale_x == 0.0 { 0.0001 } else { s.scale_x };
    let sy = if s.scale_y == 0.0 { 0.0001 } else { s.scale_y };

    let mut min_x = f64::INFINITY;
    let mut min_y = f64::INFINITY;
    let mut max_x = f64::NEG_INFINITY;
    let mut max_y = f64::NEG_INFINITY;
    for &(rx0, ry0) in &[
        (-bb.w as f64 / 2.0, -bb.h as f64 / 2.0),
        (bb.w as f64 / 2.0, -bb.h as f64 / 2.0),
        (bb.w as f64 / 2.0, bb.h as f64 / 2.0),
        (-bb.w as f64 / 2.0, bb.h as f64 / 2.0),
    ] {
        let px = rx0 * sx;
        let py = ry0 * sy;
        let wx = px * cos - py * sin + cx + s.dx;
        let wy = px * sin + py * cos + cy + s.dy;
        min_x = min_x.min(wx);
        max_x = max_x.max(wx);
        min_y = min_y.min(wy);
        max_y = max_y.max(wy);
    }
    let dx0 = 0f64.max(min_x.floor());
    let dy0 = 0f64.max(min_y.floor());
    let dx1 = (grid.width() as f64).min(max_x.ceil());
    let dy1 = (grid.height() as f64).min(max_y.ceil());

    grid.fill_rect(bb.x, bb.y, bb.w, bb.h, [0, 0, 0, 0]);
    if dx1 <= dx0 || dy1 <= dy0 {
        return;
    }
    let dw = (dx1 - dx0) as i64;
    let dh = (dy1 - dy0) as i64;
    let mut out = vec![0u8; (dw * dh * 4) as usize];
    let mut smp = empty_sample();
    for py in 0..dh {
        for px in 0..dw {
            let wx = dx0 + px as f64 + 0.5 - cx - s.dx;
            let wy = dy0 + py as f64 + 0.5 - cy - s.dy;
            let ux = (wx * cos + wy * sin) / sx + cx;
            let uy = (-wx * sin + wy * cos) / sy + cy;
            let fx = ux - bb.x as f64 - 0.5;
            let fy = uy - bb.y as f64 - 0.5;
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
    // The rect was computed from the grid size, so this cannot fail; the
    // original writeRect throws on a bad buffer, which we have sized exactly.
    let _ = grid.write_rect(dx0 as i64, dy0 as i64, dw, dh, &out);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;

    fn px(doc: &Document, id: crate::document::LayerId, x: i64, y: i64) -> [u8; 4] {
        doc.find(id)
            .and_then(|l| l.grid.pixel(x, y))
            .unwrap_or([0, 0, 0, 0])
    }

    #[test]
    fn bbox_spans_allocated_tiles_clipped() {
        let mut doc = Document::new(600, 600).unwrap();
        let l = doc.add_layer("L");
        doc.find_mut(l)
            .unwrap()
            .grid
            .fill_rect(10, 10, 100, 100, [255, 0, 0, 255]);
        assert_eq!(
            grid_bbox(&doc.find(l).unwrap().grid),
            Some(Rect {
                x: 0,
                y: 0,
                w: 256,
                h: 256
            })
        );
    }

    #[test]
    fn translate_moves_and_clears() {
        let mut doc = Document::new(8, 8).unwrap();
        let id = doc.add_layer("L");
        doc.find_mut(id)
            .unwrap()
            .grid
            .fill_rect(1, 1, 1, 1, [255, 0, 0, 255]);
        let spec = TransformSpec {
            angle_deg: 0.0,
            scale_x: 1.0,
            scale_y: 1.0,
            dx: 4.0,
            dy: 0.0,
        };
        transform_layer(doc.find_mut(id).unwrap(), &spec);
        assert_eq!(px(&doc, id, 5, 1), [255, 0, 0, 255]);
        assert_eq!(px(&doc, id, 1, 1), [0, 0, 0, 0]);
    }

    #[test]
    fn rotate_90_maps_centres() {
        let mut doc = Document::new(8, 8).unwrap();
        let id = doc.add_layer("L");
        doc.find_mut(id)
            .unwrap()
            .grid
            .fill_rect(1, 1, 1, 1, [0, 255, 0, 255]);
        let spec = TransformSpec {
            angle_deg: 90.0,
            scale_x: 1.0,
            scale_y: 1.0,
            dx: 0.0,
            dy: 0.0,
        };
        transform_layer(doc.find_mut(id).unwrap(), &spec);
        assert_eq!(px(&doc, id, 6, 1), [0, 255, 0, 255]);
        assert_eq!(px(&doc, id, 1, 1), [0, 0, 0, 0]);
    }

    #[test]
    fn rotate_180_flips() {
        let mut doc = Document::new(8, 8).unwrap();
        let id = doc.add_layer("L");
        doc.find_mut(id)
            .unwrap()
            .grid
            .fill_rect(1, 1, 1, 1, [0, 0, 255, 255]);
        let spec = TransformSpec {
            angle_deg: 180.0,
            scale_x: 1.0,
            scale_y: 1.0,
            dx: 0.0,
            dy: 0.0,
        };
        transform_layer(doc.find_mut(id).unwrap(), &spec);
        assert_eq!(px(&doc, id, 6, 6), [0, 0, 255, 255]);
        assert_eq!(px(&doc, id, 1, 1), [0, 0, 0, 0]);
    }

    #[test]
    fn scale_two_doubles() {
        let mut doc = Document::new(16, 16).unwrap();
        let id = doc.add_layer("L");
        doc.find_mut(id)
            .unwrap()
            .grid
            .fill_rect(2, 2, 4, 4, [255, 0, 0, 255]);
        let spec = TransformSpec {
            angle_deg: 0.0,
            scale_x: 2.0,
            scale_y: 2.0,
            dx: 0.0,
            dy: 0.0,
        };
        transform_layer(doc.find_mut(id).unwrap(), &spec);
        assert_eq!(px(&doc, id, 1, 1), [255, 0, 0, 255]);
        assert_eq!(px(&doc, id, 6, 6), [0, 0, 0, 0]);
        let edge = px(&doc, id, 4, 4)[3];
        assert!(edge > 0 && edge < 255);
    }

    #[test]
    fn zero_scale_does_not_crash() {
        let mut doc = Document::new(8, 8).unwrap();
        let id = doc.add_layer("L");
        doc.find_mut(id)
            .unwrap()
            .grid
            .fill_rect(2, 2, 4, 4, [255, 0, 0, 255]);
        let spec = TransformSpec {
            angle_deg: 45.0,
            scale_x: 0.0,
            scale_y: 0.0,
            dx: 0.0,
            dy: 0.0,
        };
        transform_layer(doc.find_mut(id).unwrap(), &spec);
        assert!(doc.find(id).unwrap().grid.allocated() > 0);
    }
}
