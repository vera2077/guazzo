//! Whole-document geometry: rotation, flips and trimming.
//!
//! Port of `src/engine/imageops.ts`. These return a new [`Document`];
//! layers are re-anchored, never resampled, so the transform stays exact.

use crate::document::{Document, Layer};
use crate::tile::TileGrid;

/// Remap the allocated tiles of `src` into `dst` through a point map.
fn remap_grid(src: &TileGrid, dst: &mut TileGrid, map: &dyn Fn(i64, i64) -> (i64, i64)) {
    let sw = src.width() as i64;
    let sh = src.height() as i64;
    let dw = dst.width() as i64;
    let dh = dst.height() as i64;
    src.for_each_tile_ref(|_tile, tx, ty| {
        let x0 = tx * crate::TILE as i64;
        let y0 = ty * crate::TILE as i64;
        let tw = crate::TILE.min((sw - x0).max(0) as usize);
        let th = crate::TILE.min((sh - y0).max(0) as usize);
        if tw == 0 || th == 0 {
            return;
        }
        // An axis-aligned turn maps a tile to an axis-aligned rect, so the
        // destination is the bbox of the four mapped corners.
        let (mut ax, mut ay, mut bx, mut by) = (i64::MAX, i64::MAX, i64::MIN, i64::MIN);
        for cx in [x0, x0 + tw as i64 - 1] {
            for cy in [y0, y0 + th as i64 - 1] {
                let (nx, ny) = map(cx, cy);
                ax = ax.min(nx);
                ay = ay.min(ny);
                bx = bx.max(nx);
                by = by.max(ny);
            }
        }
        let dx0 = ax.max(0);
        let dy0 = ay.max(0);
        let dx1 = bx.min(dw - 1);
        let dy1 = by.min(dh - 1);
        if dx1 < dx0 || dy1 < dy0 {
            return;
        }
        let dww = dx1 - dx0 + 1;
        let dhh = dy1 - dy0 + 1;
        let mut out = vec![0u8; (dww * dhh * 4) as usize];
        let mut raw = vec![0u8; tw * th * 4];
        let _ = src.read_rect(x0, y0, tw as i64, th as i64, &mut raw);
        for ly in 0..th {
            for lx in 0..tw {
                let (nx, ny) = map(x0 + lx as i64, y0 + ly as i64);
                if nx < dx0 || ny < dy0 || nx > dx1 || ny > dy1 {
                    continue;
                }
                let si = (ly * tw + lx) * 4;
                let di = (((ny - dy0) * dww + (nx - dx0)) * 4) as usize;
                out[di..di + 4].copy_from_slice(&raw[si..si + 4]);
            }
        }
        let _ = dst.write_rect(dx0, dy0, dww, dhh, &out);
    });
}

fn rebuild(
    src: &[Layer],
    width: i64,
    height: i64,
    map: &dyn Fn(i64, i64) -> (i64, i64),
    out: &mut Vec<Layer>,
) {
    for layer in src {
        let mut nl = layer.clone();
        nl.grid = TileGrid::new(width, height).expect("document dimensions are valid");
        remap_grid(&layer.grid, &mut nl.grid, map);
        nl.mask = layer.mask.as_ref().map(|m| {
            let mut nm = TileGrid::new(width, height).expect("document dimensions are valid");
            remap_grid(m, &mut nm, map);
            nm
        });
        // A transformed box cannot carry its old baseline or wrap width; the
        // pixels are already transformed, so dropping the recipe is honest.
        nl.text_data = None;
        nl.children.clear();
        rebuild(&layer.children, width, height, map, &mut nl.children);
        out.push(nl);
    }
}

fn transform_document(
    src: &Document,
    width: i64,
    height: i64,
    map: &dyn Fn(i64, i64) -> (i64, i64),
) -> Result<Document, String> {
    let mut out = Document::new(width, height).map_err(|e| e.to_string())?;
    out.layers.clear();
    rebuild(&src.layers, width, height, map, &mut out.layers);
    Ok(out)
}

/// Rotate 90°; `dir = 1` clockwise, `-1` counter-clockwise.
pub fn rotate90(src: &Document, dir: i32) -> Result<Document, String> {
    let w = src.height;
    let h = src.width;
    let sh = src.height;
    let sw = src.width;
    let map = move |x: i64, y: i64| -> (i64, i64) {
        if dir == 1 {
            (sh - 1 - y, x)
        } else {
            (y, sw - 1 - x)
        }
    };
    transform_document(src, w, h, &map)
}

/// Rotate 180°, implemented as two quarter turns (exact, no interpolation).
pub fn rotate180(src: &Document) -> Result<Document, String> {
    let once = rotate90(src, 1)?;
    rotate90(&once, 1)
}

/// Mirror horizontally or vertically.
pub fn flip(src: &Document, axis: &str) -> Result<Document, String> {
    let sw = src.width;
    let sh = src.height;
    let horizontal = axis == "horizontal";
    let map = move |x: i64, y: i64| -> (i64, i64) {
        (
            if horizontal { sw - 1 - x } else { x },
            if horizontal { y } else { sh - 1 - y },
        )
    };
    transform_document(src, sw, sh, &map)
}

/// Find the rectangle that excludes uniform border rows/columns.
///
/// A border pixel counts as "same" when every channel is within `tolerance`
/// of the top-left pixel. Returns `None` when the whole canvas is that colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TrimRect {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}

pub fn trim_bounds(pixels: &[u8], width: i64, height: i64, tolerance: u8) -> Option<TrimRect> {
    if width <= 0 || height <= 0 {
        return None;
    }
    let at = |x: i64, y: i64| -> [u8; 4] {
        let i = ((y * width + x) * 4) as usize;
        [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
    };
    let base = at(0, 0);
    let same = |x: i64, y: i64| -> bool {
        let p = at(x, y);
        (0..4).all(|c| p[c].abs_diff(base[c]) <= tolerance)
    };
    let row_same = |y: i64| -> bool { (0..width).all(|x| same(x, y)) };
    let col_same = |x: i64| -> bool { (0..height).all(|y| same(x, y)) };

    let mut top = 0;
    while top < height && row_same(top) {
        top += 1;
    }
    if top == height {
        return None;
    }
    let mut bottom = height - 1;
    while bottom > top && row_same(bottom) {
        bottom -= 1;
    }
    let mut left = 0;
    while left < width && col_same(left) {
        left += 1;
    }
    let mut right = width - 1;
    while right > left && col_same(right) {
        right -= 1;
    }
    Some(TrimRect {
        x: left,
        y: top,
        w: right - left + 1,
        h: bottom - top + 1,
    })
}

/// Crop a document to the rectangle found by [`trim_bounds`].
///
/// Returns `None` when the composite is uniform or already tight, so callers
/// can avoid a no-op history entry.
pub fn trim_document(doc: &Document, tolerance: u8) -> Result<Option<Document>, String> {
    let pixels = doc.composite()?;
    let Some(box_) = trim_bounds(&pixels, doc.width, doc.height, tolerance) else {
        return Ok(None);
    };
    if box_.x == 0 && box_.y == 0 && box_.w == doc.width && box_.h == doc.height {
        return Ok(None);
    }
    crate::resize::crop_document(doc, box_.x, box_.y, box_.w, box_.h).map(Some)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::LayerKind;

    fn pixel(d: &Document, x: i64, y: i64) -> [u8; 4] {
        d.layers[0].grid.pixel(x, y).unwrap_or([0, 0, 0, 0])
    }

    #[test]
    fn rotate_clockwise_moves_pixels_exactly() {
        let mut d = Document::new(3, 2).unwrap();
        let id = d.add_layer("L");
        d.find_mut(id)
            .unwrap()
            .grid
            .fill_rect(0, 0, 1, 1, [255, 0, 0, 255]);
        let r = rotate90(&d, 1).unwrap();
        assert_eq!((r.width, r.height), (2, 3));
        assert_eq!(pixel(&r, 1, 0), [255, 0, 0, 255]);
        assert_eq!(pixel(&r, 0, 0), [0, 0, 0, 0]);
    }

    #[test]
    fn rotate_preserves_groups_masks_and_drops_text() {
        let mut d = Document::new(4, 3).unwrap();
        let g = d.add_group("G");
        let id = d.add_layer_to(g, "Child").unwrap();
        {
            let l = d.find_mut(id).unwrap();
            l.text_data = Some(serde_json::json!({"lines": []}));
            l.mask = Some(TileGrid::new(4, 3).unwrap());
            l.mask
                .as_mut()
                .unwrap()
                .fill_rect(0, 0, 4, 3, [255, 0, 0, 255]);
        }
        let r = rotate90(&d, 1).unwrap();
        let child = &r.layers[0].children[0];
        assert_eq!(child.kind, LayerKind::Pixel);
        assert_eq!(
            (
                child.mask.as_ref().unwrap().width(),
                child.mask.as_ref().unwrap().height()
            ),
            (3, 4)
        );
        assert!(child.text_data.is_none());
        assert_eq!(
            child.mask.as_ref().unwrap().pixel(0, 0),
            Some([255, 0, 0, 255])
        );
    }

    #[test]
    fn flip_horizontal_mirrors() {
        let mut d = Document::new(4, 2).unwrap();
        let id = d.add_layer("L");
        d.find_mut(id)
            .unwrap()
            .grid
            .fill_rect(0, 0, 1, 1, [1, 2, 3, 255]);
        let f = flip(&d, "horizontal").unwrap();
        assert_eq!(pixel(&f, 3, 0), [1, 2, 3, 255]);
    }

    #[test]
    fn trim_finds_the_non_uniform_rect() {
        let mut px = vec![255u8; 6 * 5 * 4];
        for y in 1..4 {
            for x in 1..5 {
                let i = ((y * 6 + x) * 4) as usize;
                px[i] = 0;
            }
        }
        let r = trim_bounds(&px, 6, 5, 0).unwrap();
        assert_eq!(
            r,
            TrimRect {
                x: 1,
                y: 1,
                w: 4,
                h: 3
            }
        );
        assert!(trim_bounds(&[0u8; 6 * 5 * 4], 6, 5, 0).is_none());
    }

    #[test]
    fn trim_document_crops_to_the_composited_content() {
        let mut d = Document::new(6, 5).unwrap();
        let id = d.add_layer("L");
        d.find_mut(id)
            .unwrap()
            .grid
            .fill_rect(2, 1, 2, 1, [10, 20, 30, 255]);
        let out = trim_document(&d, 0).unwrap().expect("content should trim");
        assert_eq!((out.width, out.height), (2, 1));
        assert_eq!(pixel(&out, 0, 0), [10, 20, 30, 255]);
        assert!(trim_document(&Document::new(6, 5).unwrap(), 0)
            .unwrap()
            .is_none());
    }
}
