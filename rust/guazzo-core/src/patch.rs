//! Patch: copy pixels from a source offset into the selection, weighted by the
//! selection's own alpha. Port of `app/src/engine/patch.ts`.

use crate::jsmath::js_round;
use crate::mask::{PixelMask, SelectionMask};
use crate::tile::TileGrid;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PatchRect {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}

#[allow(clippy::too_many_arguments)]
fn slice_has_alpha(
    buf: &[u8],
    stride: i64,
    ox: i64,
    oy: i64,
    x: i64,
    y: i64,
    w: i64,
    h: i64,
) -> bool {
    for yy in 0..h {
        let row = ((y + yy - oy) * stride + (x - ox)) * 4;
        for xx in 0..w {
            if buf[(row + xx * 4 + 3) as usize] != 0 {
                return true;
            }
        }
    }
    false
}

pub fn patch_from_offset(
    grid: &mut TileGrid,
    mask: Option<&SelectionMask>,
    dx: i64,
    dy: i64,
) -> Option<PatchRect> {
    let mask = mask?;
    if dx == 0 && dy == 0 {
        return None;
    }
    let r = mask.bbox()?;
    let (x, y, w, h) = (r.x, r.y, r.w, r.h);
    let mut dest = vec![0u8; (w * h * 4) as usize];
    grid.read_rect(x, y, w, h, &mut dest).ok()?;
    let mut src = vec![0u8; (w * h * 4) as usize];
    grid.read_rect(x + dx, y + dy, w, h, &mut src).ok()?;
    let mut any = false;
    for yy in 0..h {
        for xx in 0..w {
            let i = ((yy * w + xx) * 4) as usize;
            let cov = mask.alpha_at(x + xx, y + yy) as f64 / 255.0;
            if cov <= 0.0 {
                continue;
            }
            let sa = (src[i + 3] as f64 / 255.0) * cov;
            if sa <= 0.0 {
                continue;
            }
            any = true;
            let da = (dest[i + 3] as f64 / 255.0) * (1.0 - sa);
            let oa = sa + da;
            for c in 0..3 {
                dest[i + c] = js_round(
                    (src[i + c] as f64 * sa + dest[i + c] as f64 * da)
                        / if oa == 0.0 { 1.0 } else { oa },
                )
                .clamp(0.0, 255.0) as u8;
            }
            dest[i + 3] = js_round(oa * 255.0).clamp(0.0, 255.0) as u8;
        }
    }
    if !any {
        return None;
    }
    const TILE: i64 = 256;
    let mut ty = y;
    while ty < y + h {
        let th = TILE.min(y + h - ty);
        let mut tx = x;
        while tx < x + w {
            let tw = TILE.min(x + w - tx);
            if !slice_has_alpha(&dest, w, x, y, tx, ty, tw, th) {
                tx += TILE;
                continue;
            }
            let mut buf = vec![0u8; (tw * th * 4) as usize];
            for yy in 0..th {
                let from = ((ty + yy - y) * w + (tx - x)) * 4;
                let src_slice = &dest[from as usize..(from + tw * 4) as usize];
                let dst_from = (yy * tw * 4) as usize;
                buf[dst_from..dst_from + src_slice.len()].copy_from_slice(src_slice);
            }
            let _ = grid.write_rect(tx, ty, tw, th, &buf);
            tx += TILE;
        }
        ty += TILE;
    }
    Some(PatchRect { x, y, w, h })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mask::SelectionMask;

    fn paint(g: &mut TileGrid, x: i64, y: i64, rgba: [u8; 4]) {
        g.write_rect(x, y, 1, 1, &rgba).unwrap();
    }

    #[test]
    fn selection_takes_source_colour() {
        let mut g = TileGrid::new(32, 32).unwrap();
        paint(&mut g, 5, 5, [255, 0, 0, 255]);
        paint(&mut g, 15, 5, [0, 0, 255, 255]);
        let mut mask = SelectionMask::new(32, 32);
        mask.set_alpha(5, 5, 255);
        assert!(patch_from_offset(&mut g, Some(&mask), 10, 0).is_some());
        let mut p = [0u8; 4];
        g.read_rect(5, 5, 1, 1, &mut p).unwrap();
        assert_eq!(p, [0, 0, 255, 255]);
    }

    #[test]
    fn zero_drag_and_empty_mask_do_nothing() {
        let mut g = TileGrid::new(16, 16).unwrap();
        paint(&mut g, 2, 2, [10, 20, 30, 255]);
        let empty = SelectionMask::new(16, 16);
        assert!(patch_from_offset(&mut g, Some(&empty), 0, 0).is_none());
        assert!(patch_from_offset(&mut g, Some(&empty), 4, 0).is_none());
    }

    #[test]
    fn feathered_selection_blends_toward_source() {
        let mut g = TileGrid::new(16, 16).unwrap();
        paint(&mut g, 2, 2, [0, 0, 0, 255]);
        paint(&mut g, 6, 2, [200, 200, 200, 255]);
        let mut mask = SelectionMask::new(16, 16);
        mask.set_alpha(2, 2, 128);
        patch_from_offset(&mut g, Some(&mask), 4, 0).unwrap();
        let mut p = [0u8; 4];
        g.read_rect(2, 2, 1, 1, &mut p).unwrap();
        assert!(p[0] > 90 && p[0] < 110, "expected about 100, got {}", p[0]);
    }

    #[test]
    fn patch_onto_transparent_becomes_visible() {
        let mut g = TileGrid::new(16, 16).unwrap();
        paint(&mut g, 6, 6, [200, 40, 10, 255]);
        let mut mask = SelectionMask::new(16, 16);
        mask.set_alpha(2, 2, 255);
        patch_from_offset(&mut g, Some(&mask), 4, 4).unwrap();
        let mut p = [0u8; 4];
        g.read_rect(2, 2, 1, 1, &mut p).unwrap();
        assert_eq!(p[3], 255);
        assert!(p[0] > 190);
    }
}
