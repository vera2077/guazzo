//! Sparse 1-byte-per-pixel selection alpha — the native port of
//! `src/engine/mask.ts`.
//!
//! The mask mirrors `TileGrid`: TILE×TILE byte tiles allocated on demand, so
//! an empty or rectangular selection costs its edge, not the canvas.

use crate::tile::{TileGrid, TILE_AREA};
use crate::TILE;

/// A half-open document rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}

/// Marching-ants border: merged horizontal and vertical runs.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Outline {
    /// `[x_start, x_end, y]`
    pub h: Vec<[i64; 3]>,
    /// `[y_start, y_end, x]`
    pub v: Vec<[i64; 3]>,
}

/// Per-pixel clip contract used by paint/adjust/filter.
pub trait PixelMask {
    fn alpha_at(&self, x: i64, y: i64) -> u8;
}

pub struct SelectionMask {
    width: i64,
    height: i64,
    cols: i64,
    rows: i64,
    tiles: Vec<Option<Box<[u8; TILE_AREA]>>>,
    rev: u64,
}

impl SelectionMask {
    pub fn new(width: i64, height: i64) -> Self {
        let cols = (width.max(0) + TILE as i64 - 1) / TILE as i64;
        let rows = (height.max(0) + TILE as i64 - 1) / TILE as i64;
        Self {
            width,
            height,
            cols,
            rows,
            tiles: (0..cols * rows).map(|_| None).collect(),
            rev: 0,
        }
    }

    pub fn width(&self) -> i64 {
        self.width
    }

    pub fn height(&self) -> i64 {
        self.height
    }

    pub fn revision(&self) -> u64 {
        self.rev
    }

    fn tile_index(&self, tx: i64, ty: i64) -> usize {
        (ty * self.cols + tx) as usize
    }

    fn in_bounds(&self, x: i64, y: i64) -> bool {
        x >= 0 && y >= 0 && x < self.width && y < self.height
    }

    /// Deep copy for the undo stack.
    pub fn duplicate(&self) -> Self {
        Self {
            width: self.width,
            height: self.height,
            cols: self.cols,
            rows: self.rows,
            tiles: self
                .tiles
                .iter()
                .map(|t| t.as_ref().map(|t| Box::new(**t)))
                .collect(),
            rev: self.rev,
        }
    }

    /// Byte-for-byte equality (used to avoid no-op selection history entries).
    pub fn identical(&self, other: &Self) -> bool {
        self.width == other.width
            && self.height == other.height
            && self
                .tiles
                .iter()
                .zip(other.tiles.iter())
                .all(|(a, b)| match (a, b) {
                    (None, None) => true,
                    (Some(a), Some(b)) => a == b,
                    _ => false,
                })
    }

    /// Bytes this mask actually holds.
    pub fn allocated_bytes(&self) -> usize {
        self.tiles.iter().flatten().count() * TILE_AREA
    }

    /// Border as merged horizontal/vertical runs, for marching ants.
    pub fn outline(&self) -> Outline {
        self.compute_outline()
    }

    fn compute_outline(&self) -> Outline {
        let mut out = Outline::default();
        let Some(b) = self.bbox() else {
            return out;
        };
        let x1 = b.x + b.w;
        let y1 = b.y + b.h;
        let on = |x: i64, y: i64| self.alpha_at(x, y) >= 128;
        for y in b.y..=y1 {
            let mut run = -1i64;
            for x in b.x..=x1 {
                let edge = x < x1 && on(x, y) != on(x, y - 1);
                if edge && run < 0 {
                    run = x;
                } else if !edge && run >= 0 {
                    out.h.push([run, x, y]);
                    run = -1;
                }
            }
        }
        for x in b.x..=x1 {
            let mut run = -1i64;
            for y in b.y..=y1 {
                let edge = y < y1 && on(x, y) != on(x - 1, y);
                if edge && run < 0 {
                    run = y;
                } else if !edge && run >= 0 {
                    out.v.push([run, y, x]);
                    run = -1;
                }
            }
        }
        out
    }

    fn set_px(&mut self, x: i64, y: i64, on: bool) {
        self.set_alpha(x, y, if on { 255 } else { 0 });
    }

    pub fn clear(&mut self) {
        self.rev = self.rev.wrapping_add(1);
        self.tiles.fill(None);
    }

    /// Iterate allocated mask tiles row-major.
    pub fn for_each_tile(&self, mut f: impl FnMut(&[u8; TILE_AREA], i64, i64, i64, i64)) {
        for ty in 0..self.rows {
            for tx in 0..self.cols {
                if let Some(t) = &self.tiles[self.tile_index(tx, ty)] {
                    f(t, tx, ty, tx * TILE as i64, ty * TILE as i64);
                }
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.tiles.iter().all(|t| t.is_none())
    }

    /// Bounding box of selected pixels, or `None` when empty.
    pub fn bbox(&self) -> Option<Rect> {
        let mut min_x = i64::MAX;
        let mut min_y = i64::MAX;
        let mut max_x = i64::MIN;
        let mut max_y = i64::MIN;
        self.for_each_tile(|t, _tx, _ty, bx, by| {
            for yy in 0..TILE as i64 {
                for xx in 0..TILE as i64 {
                    if t[(yy as usize) * TILE + xx as usize] != 0 {
                        let gx = bx + xx;
                        let gy = by + yy;
                        min_x = min_x.min(gx);
                        min_y = min_y.min(gy);
                        max_x = max_x.max(gx);
                        max_y = max_y.max(gy);
                    }
                }
            }
        });
        (min_x != i64::MAX).then(|| Rect {
            x: min_x,
            y: min_y,
            w: max_x - min_x + 1,
            h: max_y - min_y + 1,
        })
    }

    /// Bulk-load a full-width region map (non-zero = selected).
    pub fn fill_from_map(&mut self, map: &[u8], bbox: Rect, alpha: u8) {
        if alpha == 0 {
            return;
        }
        let v = alpha;
        let x1 = bbox.x.max(0);
        let y1 = bbox.y.max(0);
        let x2 = (bbox.x + bbox.w).min(self.width);
        let y2 = (bbox.y + bbox.h).min(self.height);
        if x1 >= x2 || y1 >= y2 {
            return;
        }
        let mut changed = false;
        for ty in y1.div_euclid(TILE as i64)..=(y2 - 1).div_euclid(TILE as i64) {
            for tx in x1.div_euclid(TILE as i64)..=(x2 - 1).div_euclid(TILE as i64) {
                let bx = tx * TILE as i64;
                let by = ty * TILE as i64;
                let sx = x1.max(bx);
                let ex = x2.min(bx + TILE as i64);
                let sy = y1.max(by);
                let ey = y2.min(by + TILE as i64);
                let i = self.tile_index(tx, ty);
                for y in sy..ey {
                    let row = (y * self.width) as usize;
                    let off = ((y - by) as usize) * TILE;
                    for x in sx..ex {
                        if map.get(row + x as usize).copied().unwrap_or(0) == 0 {
                            continue;
                        }
                        if self.tiles[i].is_none() {
                            self.tiles[i] = Some(Box::new([0u8; TILE_AREA]));
                        }
                        let t = self.tiles[i].as_mut().unwrap();
                        let o = off + (x - bx) as usize;
                        if t[o] != v {
                            t[o] = v;
                            changed = true;
                        }
                    }
                }
            }
        }
        if changed {
            self.rev = self.rev.wrapping_add(1);
        }
    }

    pub fn select_rect(&mut self, x: f64, y: f64, w: f64, h: f64) {
        let x1 = x.floor().max(0.0) as i64;
        let y1 = y.floor().max(0.0) as i64;
        let x2 = (x + w).ceil().min(self.width as f64) as i64;
        let y2 = (y + h).ceil().min(self.height as f64) as i64;
        for gy in y1..y2 {
            for gx in x1..x2 {
                self.set_px(gx, gy, true);
            }
        }
    }

    pub fn select_ellipse(&mut self, x: f64, y: f64, w: f64, h: f64) {
        if w <= 0.0 || h <= 0.0 {
            return;
        }
        let cx = x + w / 2.0;
        let cy = y + h / 2.0;
        let rx = w / 2.0;
        let ry = h / 2.0;
        let x1 = x.floor().max(0.0) as i64;
        let y1 = y.floor().max(0.0) as i64;
        let x2 = (x + w).ceil().min(self.width as f64) as i64;
        let y2 = (y + h).ceil().min(self.height as f64) as i64;
        for gy in y1..y2 {
            for gx in x1..x2 {
                let dx = (gx as f64 + 0.5 - cx) / rx;
                let dy = (gy as f64 + 0.5 - cy) / ry;
                if dx * dx + dy * dy <= 1.0 {
                    self.set_px(gx, gy, true);
                }
            }
        }
    }

    /// Even-odd / nonzero point-in-polygon at 4×4 supersampled pixel centres.
    pub fn select_polygon(&mut self, points: &[[f64; 2]], nonzero: bool) -> bool {
        if points.len() < 3 {
            return false;
        }
        let mut min_x = f64::INFINITY;
        let mut min_y = f64::INFINITY;
        let mut max_x = f64::NEG_INFINITY;
        let mut max_y = f64::NEG_INFINITY;
        for p in points {
            min_x = min_x.min(p[0]);
            min_y = min_y.min(p[1]);
            max_x = max_x.max(p[0]);
            max_y = max_y.max(p[1]);
        }
        let x1 = min_x.floor().max(0.0) as i64;
        let y1 = min_y.floor().max(0.0) as i64;
        let x2 = max_x.ceil().min(self.width as f64) as i64;
        let y2 = max_y.ceil().min(self.height as f64) as i64;
        if x2 <= x1 || y2 <= y1 {
            return false;
        }
        const SS: i64 = 4;
        const S: f64 = (SS * SS) as f64;
        let mut any = false;
        for gy in y1..y2 {
            for gx in x1..x2 {
                let mut hits = 0u32;
                for sy in 0..SS {
                    let py = gy as f64 + (sy as f64 + 0.5) / SS as f64;
                    for sx in 0..SS {
                        let px = gx as f64 + (sx as f64 + 0.5) / SS as f64;
                        let mut inside = false;
                        let mut wind = 0i32;
                        let mut j = points.len() - 1;
                        for i in 0..points.len() {
                            let xi = points[i][0];
                            let yi = points[i][1];
                            let xj = points[j][0];
                            let yj = points[j][1];
                            if (yi > py) != (yj > py) && px < (xj - xi) * (py - yi) / (yj - yi) + xi
                            {
                                inside = !inside;
                                wind += if yi < yj { 1 } else { -1 };
                            }
                            j = i;
                        }
                        if if nonzero { wind != 0 } else { inside } {
                            hits += 1;
                        }
                    }
                }
                if hits > 0 {
                    self.set_alpha(gx, gy, ((hits as f64 / S) * 255.0).round() as u8);
                    any = true;
                }
            }
        }
        any
    }

    /// Flip selection inside the document bounds (allocates every tile).
    pub fn invert(&mut self) {
        self.rev = self.rev.wrapping_add(1);
        for ty in 0..self.rows {
            for tx in 0..self.cols {
                let i = self.tile_index(tx, ty);
                let t = self.tiles[i].get_or_insert_with(|| Box::new([0u8; TILE_AREA]));
                for v in t.iter_mut() {
                    *v = 255 - *v;
                }
            }
        }
    }

    /// True when every selected pixel is inside the bbox border (fast paths).
    pub fn is_rect(&self) -> Option<Rect> {
        let b = self.bbox()?;
        let mut solid = true;
        let mut gx = b.x;
        while gx < b.x + b.w && solid {
            if self.alpha_at(gx, b.y) == 0 || self.alpha_at(gx, b.y + b.h - 1) == 0 {
                solid = false;
            }
            gx += 1;
        }
        let mut gy = b.y;
        while gy < b.y + b.h && solid {
            if self.alpha_at(b.x, gy) == 0 || self.alpha_at(b.x + b.w - 1, gy) == 0 {
                solid = false;
            }
            gy += 1;
        }
        solid.then_some(b)
    }
}

impl PixelMask for SelectionMask {
    fn alpha_at(&self, x: i64, y: i64) -> u8 {
        if !self.in_bounds(x, y) {
            return 0;
        }
        let tx = x.div_euclid(TILE as i64);
        let ty = y.div_euclid(TILE as i64);
        let Some(t) = &self.tiles[self.tile_index(tx, ty)] else {
            return 0;
        };
        let off = ((y - ty * TILE as i64) * TILE as i64 + (x - tx * TILE as i64)) as usize;
        t[off]
    }
}

impl SelectionMask {
    /// Public per-pixel writer: 0 clears, 255 selects, between feathers.
    pub fn set_alpha(&mut self, x: i64, y: i64, alpha: u8) {
        let v = alpha;
        if !self.in_bounds(x, y) {
            return;
        }
        let tx = x.div_euclid(TILE as i64);
        let ty = y.div_euclid(TILE as i64);
        let i = self.tile_index(tx, ty);
        if self.tiles[i].is_none() {
            if v == 0 {
                return;
            }
            self.tiles[i] = Some(Box::new([0u8; TILE_AREA]));
        }
        let off = ((y - ty * TILE as i64) * TILE as i64 + (x - tx * TILE as i64)) as usize;
        let t = self.tiles[i].as_mut().unwrap();
        if t[off] == v {
            return;
        }
        t[off] = v;
        self.rev = self.rev.wrapping_add(1);
    }
}

/// Erase layer pixels under a selection mask (the Delete key).
pub fn clear_masked(grid: &mut TileGrid, mask: &SelectionMask) {
    let (gw, gh) = (grid.width() as i64, grid.height() as i64);
    mask.for_each_tile(|mt, tx, ty, bx, by| {
        let Some(tile) = grid.tile(tx, ty, false) else {
            return;
        };
        let mut touched = false;
        for yy in 0..TILE {
            for xx in 0..TILE {
                let ma = mt[yy * TILE + xx];
                if ma == 0 {
                    continue;
                }
                let doc_x = bx + xx as i64;
                let doc_y = by + yy as i64;
                if doc_x >= gw || doc_y >= gh {
                    continue;
                }
                let p = (yy * TILE + xx) * 4;
                let a = tile.data[p + 3];
                if a == 0 {
                    continue;
                }
                tile.data[p + 3] = (a as f64 * (1.0 - ma as f64 / 255.0)).round_ties_even() as u8;
                touched = true;
            }
        }
        if touched {
            tile.version = tile.version.wrapping_add(1);
        }
    });
}

impl Clone for SelectionMask {
    fn clone(&self) -> Self {
        self.duplicate()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(g: &TileGrid, x: i64, y: i64) -> Vec<u8> {
        let mut out = [0u8; 4];
        g.read_rect(x, y, 1, 1, &mut out).unwrap();
        out.to_vec()
    }

    #[test]
    fn set_alpha_roundtrip_and_bounds() {
        let mut m = SelectionMask::new(8, 8);
        assert!(m.is_empty());
        m.select_rect(2.0, 2.0, 3.0, 2.0);
        assert!(!m.is_empty());
        assert_eq!(m.alpha_at(2, 2), 255);
        assert_eq!(m.alpha_at(4, 3), 255);
        assert_eq!(m.alpha_at(5, 3), 0);
        assert_eq!(m.alpha_at(-1, 0), 0);
        assert_eq!(m.alpha_at(8, 8), 0);
        m.clear();
        assert!(m.is_empty());
    }

    #[test]
    fn ellipse_membership_uses_pixel_centers() {
        let mut m = SelectionMask::new(8, 8);
        m.select_ellipse(0.0, 0.0, 6.0, 4.0);
        assert_eq!(m.alpha_at(3, 2), 255);
        assert_eq!(m.alpha_at(0, 0), 0);
        assert_eq!(m.alpha_at(0, 3), 0);
    }

    #[test]
    fn polygon_even_odd_ray_casting() {
        let mut m = SelectionMask::new(8, 8);
        m.select_polygon(&[[0.0, 0.0], [6.0, 0.0], [0.0, 6.0]], false);
        assert_eq!(m.alpha_at(1, 1), 255);
        assert_eq!(m.alpha_at(5, 5), 0);
        assert_eq!(m.alpha_at(3, 1), 255);
    }

    #[test]
    fn invert_flips_inside_bounds() {
        let mut m = SelectionMask::new(8, 8);
        m.select_rect(3.0, 3.0, 2.0, 2.0);
        m.invert();
        assert_eq!(m.alpha_at(3, 3), 0);
        assert_eq!(m.alpha_at(0, 0), 255);
        assert_eq!(m.alpha_at(7, 7), 255);
    }

    #[test]
    fn bbox_and_is_rect_fast_path() {
        let mut r = SelectionMask::new(8, 8);
        r.select_rect(2.0, 2.0, 3.0, 2.0);
        assert_eq!(
            r.bbox(),
            Some(Rect {
                x: 2,
                y: 2,
                w: 3,
                h: 2
            })
        );
        assert_eq!(
            r.is_rect(),
            Some(Rect {
                x: 2,
                y: 2,
                w: 3,
                h: 2
            })
        );
        let mut e = SelectionMask::new(8, 8);
        e.select_ellipse(0.0, 0.0, 6.0, 6.0);
        assert_eq!(e.is_rect(), None);
    }

    #[test]
    fn clear_masked_erases_under_mask_and_keeps_rgb() {
        let mut g = TileGrid::new(8, 8).unwrap();
        g.fill_rect(0, 0, 8, 8, [255, 0, 0, 255]);
        let mut m = SelectionMask::new(8, 8);
        m.select_rect(2.0, 2.0, 3.0, 2.0);
        clear_masked(&mut g, &m);
        assert_eq!(px(&g, 2, 2), [255, 0, 0, 0]);
        assert_eq!(px(&g, 4, 3), [255, 0, 0, 0]);
        assert_eq!(px(&g, 0, 0), [255, 0, 0, 255]);
    }

    #[test]
    fn clone_is_independent() {
        let mut m = SelectionMask::new(40, 40);
        m.select_rect(4.0, 4.0, 12.0, 12.0);
        let copy = m.clone();
        assert_eq!(copy.alpha_at(8, 8), 255);
        assert_eq!(copy.alpha_at(30, 30), 0);
        m.set_alpha(8, 8, 0);
        assert_eq!(m.alpha_at(8, 8), 0);
        assert_eq!(copy.alpha_at(8, 8), 255);
        assert!(copy.allocated_bytes() > 0);
        assert!(copy.allocated_bytes() <= 4 * TILE * TILE);
        assert_eq!(SelectionMask::new(40, 40).allocated_bytes(), 0);
    }

    #[test]
    fn invert_keeps_partial_coverage() {
        let mut m = SelectionMask::new(16, 16);
        m.set_alpha(1, 1, 143);
        m.set_alpha(2, 1, 191);
        m.set_alpha(3, 1, 255);
        m.invert();
        assert_eq!(m.alpha_at(1, 1), 112);
        assert_eq!(m.alpha_at(2, 1), 64);
        assert_eq!(m.alpha_at(3, 1), 0);
        assert_eq!(m.alpha_at(9, 9), 255);
    }

    #[test]
    fn polygon_edge_is_antialiased() {
        let mut m = SelectionMask::new(24, 24);
        assert!(m.select_polygon(&[[0.0, 0.0], [24.0, 0.0], [0.0, 24.0]], true));
        let partial = (0..24)
            .flat_map(|y| (0..24).map(move |x| (x, y)))
            .filter(|&(x, y)| {
                let a = m.alpha_at(x, y);
                a > 0 && a < 255
            })
            .count();
        assert!(partial >= 8, "expected a soft diagonal edge, got {partial}");
        assert_eq!(m.alpha_at(1, 1), 255);
        assert_eq!(m.alpha_at(22, 22), 0);
    }

    #[test]
    fn degenerate_polygon_does_not_clear() {
        let mut m = SelectionMask::new(16, 16);
        m.select_rect(0.0, 0.0, 8.0, 8.0);
        assert_eq!(m.alpha_at(4, 4), 255);
        assert!(!m.select_polygon(&[[3.0, 3.0], [3.0, 3.0], [3.0, 3.0]], false));
        assert_eq!(m.alpha_at(4, 4), 255);
        assert!(!m.select_polygon(&[[0.0, 0.0], [1.0, 0.0]], false));
    }
}
