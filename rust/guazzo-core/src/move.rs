//! Move tool pixel plumbing. Port of `src/engine/move.ts`.
//!
//! A drag takes one snapshot of the layer, then re-derives the layer from that
//! snapshot for every pointer position. Shifting the tiles themselves would
//! shave pixels off at the canvas edges on every move.

use crate::mask::{PixelMask, Rect};
use crate::tile::TileGrid;
use crate::TILE;

/// Whole-layer snapshot, plus the bbox of the allocated tiles.
#[derive(Clone)]
pub struct GridSnapshot {
    pub w: i64,
    pub h: i64,
    pub data: Vec<u8>,
    pub bounds: Option<Rect>,
}

/// Bbox of the allocated tiles. Allocated tiles over-approximate the content
/// but this is O(allocated tiles), not O(pixels).
fn tile_bounds(grid: &TileGrid, w: i64, h: i64) -> Option<Rect> {
    let mut x0 = i64::MAX;
    let mut y0 = i64::MAX;
    let mut x1: i64 = -1;
    let mut y1: i64 = -1;
    grid.for_each_tile_ref(|_t, tx, ty| {
        let bx = tx * TILE as i64;
        let by = ty * TILE as i64;
        x0 = x0.min(bx);
        y0 = y0.min(by);
        x1 = x1.max(bx + TILE as i64);
        y1 = y1.max(by + TILE as i64);
    });
    if x1 < 0 {
        return None;
    }
    let ax = x0.max(0);
    let ay = y0.max(0);
    Some(Rect {
        x: ax,
        y: ay,
        w: w.min(x1) - ax,
        h: h.min(y1) - ay,
    })
}

/// Whole-layer snapshot.
pub fn snapshot_grid(grid: &TileGrid) -> GridSnapshot {
    let w = grid.width() as i64;
    let h = grid.height() as i64;
    let mut data = vec![0u8; (w * h * 4) as usize];
    // The buffer is exactly the grid size, so this cannot fail.
    let _ = grid.read_rect(0, 0, w, h, &mut data);
    GridSnapshot {
        w,
        h,
        data,
        bounds: tile_bounds(grid, w, h),
    }
}

/// Rewrite the layer as `snap` translated by `(dx, dy)`. With a mask, only
/// pixels inside the mask travel and everything else stays where it was.
///
/// Only the union of the content's old and new rectangles is touched. Everything
/// outside it is transparent in both the source and the result, so not writing
/// it is the same as writing zeros.
pub fn apply_layer_move(
    grid: &mut TileGrid,
    snap: &GridSnapshot,
    dx: i64,
    dy: i64,
    mask: Option<&dyn PixelMask>,
) -> Option<Rect> {
    let w = snap.w;
    let h = snap.h;
    let src = &snap.data;
    grid.clear_allocated();
    let b = snap.bounds?;

    let x0 = 0.max(b.x.min(b.x + dx));
    let y0 = 0.max(b.y.min(b.y + dy));
    let x1 = (w - 1).min((b.x + b.w - 1).max(b.x + b.w - 1 + dx));
    let y1 = (h - 1).min((b.y + b.h - 1).max(b.y + b.h - 1 + dy));
    if x1 < x0 || y1 < y0 {
        return None;
    }

    let uw = x1 - x0 + 1;
    let uh = y1 - y0 + 1;
    let mut out = vec![0u8; (uw * uh * 4) as usize];

    for gy in y0..=y1 {
        let sy = gy - dy;
        for gx in x0..=x1 {
            let sx = gx - dx;
            let di = (((gy - y0) * uw + (gx - x0)) * 4) as usize;
            let in_source = sx >= b.x && sx < b.x + b.w && sy >= b.y && sy < b.y + b.h;
            if in_source && mask.is_none_or(|m| m.alpha_at(sx, sy) != 0) {
                let sp = ((sy * w + sx) * 4) as usize;
                if src[sp + 3] != 0 {
                    out[di..di + 4].copy_from_slice(&src[sp..sp + 4]);
                    continue;
                }
            }
            // Pixels outside the selection stay put. Anything that carries
            // paint is inside the snapshot bbox, which the union covers.
            if mask.is_some_and(|m| m.alpha_at(gx, gy) == 0) {
                let sp = ((gy * w + gx) * 4) as usize;
                out[di..di + 4].copy_from_slice(&src[sp..sp + 4]);
            }
        }
    }

    // The buffer is exactly the rect size, so this cannot fail.
    let _ = grid.write_rect(x0, y0, uw, uh, &out);
    Some(Rect {
        x: x0,
        y: y0,
        w: uw,
        h: uh,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mask::SelectionMask;

    fn put(g: &mut TileGrid, x: i64, y: i64, rgba: [u8; 4]) {
        g.write_rect(x, y, 1, 1, &rgba).unwrap();
    }

    fn px(g: &TileGrid, x: i64, y: i64) -> [u8; 4] {
        let mut b = [0u8; 4];
        g.read_rect(x, y, 1, 1, &mut b).unwrap();
        b
    }

    fn striped_source() -> Vec<u8> {
        // Deterministic high-frequency content with holes and translucent bands,
        // so both the copy and the leave-in-place branches are exercised.
        let w = 24usize;
        let h = 20usize;
        let mut seed = 0x2f6e2b1u32;
        let mut rand = || {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            (seed >> 16) & 0xffff
        };
        let mut source = vec![0u8; w * h * 4];
        for y in 4..15 {
            for x in 5..18 {
                let i = (y * w + x) * 4;
                let r = rand();
                source[i] = (r & 0xff) as u8;
                source[i + 1] = ((r >> 3) & 0xff) as u8;
                source[i + 2] = ((r >> 6) & 0xff) as u8;
                source[i + 3] = if r % 11 == 0 {
                    0
                } else if r % 7 == 0 {
                    128
                } else {
                    255
                };
            }
        }
        source
    }

    fn reference(source: &[u8], dx: i64, dy: i64, mask: Option<&SelectionMask>) -> Vec<u8> {
        let w = 24i64;
        let h = 20i64;
        let mut out = vec![0u8; (w * h * 4) as usize];
        if let Some(m) = mask {
            for y in 0..h {
                for x in 0..w {
                    if m.alpha_at(x, y) != 0 {
                        continue;
                    }
                    let i = ((y * w + x) * 4) as usize;
                    out[i..i + 4].copy_from_slice(&source[i..i + 4]);
                }
            }
        }
        for y in 0..h {
            for x in 0..w {
                let sx = x - dx;
                let sy = y - dy;
                if sx < 0 || sy < 0 || sx >= w || sy >= h {
                    continue;
                }
                if mask.is_some_and(|m| m.alpha_at(sx, sy) == 0) {
                    continue;
                }
                let from = ((sy * w + sx) * 4) as usize;
                if source[from + 3] == 0 {
                    continue;
                }
                let to = ((y * w + x) * 4) as usize;
                out[to..to + 4].copy_from_slice(&source[from..from + 4]);
            }
        }
        out
    }

    #[test]
    fn shifts_content_and_clears_the_old_position() {
        let mut g = TileGrid::new(40, 40).unwrap();
        put(&mut g, 10, 12, [255, 0, 0, 255]);
        let snap = snapshot_grid(&g);
        let rect = apply_layer_move(&mut g, &snap, 5, 7, None).unwrap();
        assert_eq!(px(&g, 10, 12), [0, 0, 0, 0]);
        assert_eq!(px(&g, 15, 19), [255, 0, 0, 255]);
        // Bounds come from allocated tiles, so the window is at least tile-aligned
        // and always covers both the vacated and the painted position.
        assert!(rect.x <= 5 && rect.y <= 7);
        assert!(rect.x + rect.w > 15 && rect.y + rect.h > 19);

        // Absolute offsets: replaying from the same snapshot is idempotent.
        apply_layer_move(&mut g, &snap, 5, 7, None).unwrap();
        assert_eq!(px(&g, 15, 19), [255, 0, 0, 255]);
        assert_eq!(px(&g, 10, 12), [0, 0, 0, 0]);
    }

    #[test]
    fn clips_content_that_leaves_the_canvas() {
        let mut g = TileGrid::new(16, 16).unwrap();
        put(&mut g, 2, 2, [0, 255, 0, 255]);
        let snap = snapshot_grid(&g);
        apply_layer_move(&mut g, &snap, -8, 0, None).unwrap();
        assert_eq!(px(&g, 2, 2), [0, 0, 0, 0]);
        assert!(g.allocated() == 0 || px(&g, 0, 0)[3] == 0);
    }

    #[test]
    fn masked_move_carries_only_selected_pixels() {
        let mut g = TileGrid::new(20, 20).unwrap();
        put(&mut g, 4, 4, [255, 0, 0, 255]);
        put(&mut g, 14, 4, [0, 0, 255, 255]);
        let mut mask = SelectionMask::new(20, 20);
        mask.select_rect(0.0, 0.0, 10.0, 20.0);
        let snap = snapshot_grid(&g);

        apply_layer_move(&mut g, &snap, 6, 0, Some(&mask)).unwrap();
        assert_eq!(px(&g, 4, 4), [0, 0, 0, 0]);
        assert_eq!(px(&g, 10, 4), [255, 0, 0, 255]);
        assert_eq!(px(&g, 14, 4), [0, 0, 255, 255]);
    }

    #[test]
    fn union_window_matches_a_full_canvas_reference() {
        let w = 24i64;
        let h = 20i64;
        let source = striped_source();
        let mut mask = SelectionMask::new(24, 20);
        mask.select_rect(4.0, 3.0, 11.0, 9.0);
        for use_mask in [false, true] {
            for (dx, dy) in [
                (0, 0),
                (3, -2),
                (-7, 4),
                (30, 30),
                (-99, 0),
                (1, 1),
                (-12, -9),
            ] {
                let mut g = TileGrid::new(w, h).unwrap();
                g.write_rect(0, 0, w, h, &source).unwrap();
                let snap = snapshot_grid(&g);
                apply_layer_move(
                    &mut g,
                    &snap,
                    dx,
                    dy,
                    if use_mask { Some(&mask) } else { None },
                )
                .unwrap();
                let mut got = vec![0u8; (w * h * 4) as usize];
                g.read_rect(0, 0, w, h, &mut got).unwrap();
                assert_eq!(
                    got,
                    reference(&source, dx, dy, if use_mask { Some(&mask) } else { None }),
                    "offset {dx},{dy} mask={use_mask}"
                );
            }
        }
    }

    #[test]
    fn returned_rect_covers_every_changed_pixel() {
        let w = 600i64;
        let h = 40i64;
        let mut g = TileGrid::new(w, h).unwrap();
        let mut buf = vec![0u8; (w * h * 4) as usize];
        for y in 8..12 {
            for x in 300..309 {
                buf[((y * w + x) * 4 + 3) as usize] = 255;
            }
        }
        g.write_rect(0, 0, w, h, &buf).unwrap();
        let snap = snapshot_grid(&g);
        let mut before = vec![0u8; (w * h * 4) as usize];
        g.read_rect(0, 0, w, h, &mut before).unwrap();

        let rect = apply_layer_move(&mut g, &snap, 3, 2, None).unwrap();
        let mut after = vec![0u8; (w * h * 4) as usize];
        g.read_rect(0, 0, w, h, &mut after).unwrap();
        assert!(rect.x >= 0 && rect.y >= 0 && rect.x + rect.w <= w && rect.y + rect.h <= h);
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                if before[i] == after[i] && before[i + 3] == after[i + 3] {
                    continue;
                }
                assert!(
                    x >= rect.x && x < rect.x + rect.w && y >= rect.y && y < rect.y + rect.h,
                    "pixel {x},{y} changed outside the returned rect"
                );
            }
        }
    }

    #[test]
    fn small_content_gets_a_small_union_window() {
        let mut g = TileGrid::new(600, 600).unwrap();
        put(&mut g, 300, 300, [1, 2, 3, 255]);
        let snap = snapshot_grid(&g);
        let rect = apply_layer_move(&mut g, &snap, 3, 0, None).unwrap();
        // One allocated tile, so the union is the tile span plus the 3 px shift.
        assert_eq!((rect.x, rect.y, rect.w), (256, 256, 259));
    }
}
