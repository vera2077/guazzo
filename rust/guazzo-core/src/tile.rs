//! Sparse 256×256 RGBA tile storage — the native port of `src/engine/tile.ts`.
//!
//! Pixels are straight-alpha RGBA bytes, row-major, tile-local. A grid only
//! allocates tiles that have been painted, so empty layers stay cheap.

use crate::TILE;

pub const TILE_AREA: usize = TILE * TILE;
pub const TILE_BYTES: usize = TILE_AREA * 4;

/// One allocated 256×256 RGBA tile.
pub struct Tile {
    pub data: Box<[u8; TILE_BYTES]>,
    /// bumped on every mutation; the compositor uses it to skip clean tiles
    pub version: u32,
}

impl Tile {
    fn new() -> Self {
        Self {
            data: Box::new([0u8; TILE_BYTES]),
            version: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadDimensions;

impl std::fmt::Display for BadDimensions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("TileGrid: bad dimensions")
    }
}

impl std::error::Error for BadDimensions {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TileRect {
    /// tile-local clip start
    pub cx: usize,
    pub cy: usize,
    pub cw: usize,
    pub ch: usize,
    /// tile origin in document coordinates
    pub bx: i64,
    pub by: i64,
}

/// A sparse grid of RGBA tiles.
pub struct TileGrid {
    width: u32,
    height: u32,
    cols: u32,
    rows: u32,
    tiles: Vec<Option<Tile>>,
}

impl std::fmt::Debug for TileGrid {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TileGrid")
            .field("width", &self.width)
            .field("height", &self.height)
            .field(
                "allocated",
                &self.tiles.iter().filter(|t| t.is_some()).count(),
            )
            .finish()
    }
}

impl Clone for TileGrid {
    fn clone(&self) -> Self {
        Self {
            width: self.width,
            height: self.height,
            cols: self.cols,
            rows: self.rows,
            tiles: self
                .tiles
                .iter()
                .map(|t| {
                    t.as_ref().map(|tile| Tile {
                        data: tile.data.clone(),
                        version: tile.version,
                    })
                })
                .collect(),
        }
    }
}

impl TileGrid {
    pub fn new(width: i64, height: i64) -> Result<Self, BadDimensions> {
        if width <= 0 || height <= 0 {
            return Err(BadDimensions);
        }
        let width = width as u32;
        let height = height as u32;
        let cols = width.div_ceil(TILE as u32);
        let rows = height.div_ceil(TILE as u32);
        Ok(Self {
            width,
            height,
            cols,
            rows,
            tiles: (0..cols * rows).map(|_| None).collect(),
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn cols(&self) -> u32 {
        self.cols
    }

    pub fn rows(&self) -> u32 {
        self.rows
    }

    fn index(&self, tx: i64, ty: i64) -> Option<usize> {
        if tx < 0 || ty < 0 || tx >= self.cols as i64 || ty >= self.rows as i64 {
            return None;
        }
        Some((ty as usize) * (self.cols as usize) + tx as usize)
    }

    /// get (or create) the tile at tile coordinates
    pub fn tile(&mut self, tx: i64, ty: i64, create: bool) -> Option<&mut Tile> {
        let i = self.index(tx, ty)?;
        if self.tiles[i].is_none() && create {
            self.tiles[i] = Some(Tile::new());
        }
        self.tiles[i].as_mut()
    }

    /// Read-only tile lookup; does not allocate.
    pub fn tile_ref(&self, tx: i64, ty: i64) -> Option<&Tile> {
        let i = self.index(tx, ty)?;
        self.tiles.get(i)?.as_ref()
    }

    /// tile coordinates for a document pixel (floor, including negatives)
    pub fn tile_of(x: i64, y: i64) -> (i64, i64) {
        (x.div_euclid(TILE as i64), y.div_euclid(TILE as i64))
    }

    /// Read one document pixel, or `None` when it is outside or unallocated.
    pub fn pixel(&self, x: i64, y: i64) -> Option<[u8; 4]> {
        if x < 0 || y < 0 || x >= self.width as i64 || y >= self.height as i64 {
            return None;
        }
        let (tx, ty) = Self::tile_of(x, y);
        let i = (ty as usize) * (self.cols as usize) + tx as usize;
        let tile = self.tiles.get(i)?.as_ref()?;
        let px = x.rem_euclid(TILE as i64) as usize;
        let py = y.rem_euclid(TILE as i64) as usize;
        let p = (py * TILE + px) * 4;
        Some([
            tile.data[p],
            tile.data[p + 1],
            tile.data[p + 2],
            tile.data[p + 3],
        ])
    }

    /// number of allocated tiles
    pub fn allocated(&self) -> usize {
        self.tiles.iter().filter(|t| t.is_some()).count()
    }

    /// Row-major iteration over allocated tiles.
    pub fn for_each_tile(&mut self, mut f: impl FnMut(&mut Tile, i64, i64)) {
        for ty in 0..self.rows as i64 {
            for tx in 0..self.cols as i64 {
                if let Some(t) = self.tile(tx, ty, false) {
                    f(t, tx, ty);
                }
            }
        }
    }

    /// Read-only row-major iteration over allocated tiles.
    pub fn for_each_tile_ref(&self, mut f: impl FnMut(&Tile, i64, i64)) {
        for ty in 0..self.rows as i64 {
            for tx in 0..self.cols as i64 {
                let i = (ty as usize) * (self.cols as usize) + tx as usize;
                if let Some(t) = self.tiles.get(i).and_then(Option::as_ref) {
                    f(t, tx, ty);
                }
            }
        }
    }

    /// A change stamp that folds (tile index, version) over allocated tiles.
    pub fn stamp(&mut self) -> u32 {
        let mut h: u32 = 0x811c_9dc5;
        let cols = self.cols;
        self.for_each_tile(|tile, tx, ty| {
            let idx = ty as u32 * cols + tx as u32;
            let mixed = idx.wrapping_mul(2_654_435_761).wrapping_add(tile.version);
            h = (h ^ mixed).wrapping_mul(16_777_619);
        });
        h
    }

    /// Zero every allocated tile in place, keeping the allocations.
    pub fn clear_allocated(&mut self) {
        self.for_each_tile(|t, _, _| {
            t.data.fill(0);
            t.version = t.version.wrapping_add(1);
        });
    }

    /// Visit every allocated tile intersecting a document-space rect. The
    /// clip is tile-local; `create` materializes empty tiles for writers.
    pub fn for_each_tile_in_rect(
        &mut self,
        x: i64,
        y: i64,
        w: i64,
        h: i64,
        create: bool,
        mut f: impl FnMut(&mut Tile, TileRect),
    ) {
        let Some((x0, y0, x1, y1)) = self.clip(x, y, w, h) else {
            return;
        };
        let txa = x0.div_euclid(TILE as i64);
        let tya = y0.div_euclid(TILE as i64);
        let txb = (x1 - 1).div_euclid(TILE as i64);
        let tyb = (y1 - 1).div_euclid(TILE as i64);
        for ty in tya..=tyb {
            for tx in txa..=txb {
                let Some(t) = self.tile(tx, ty, create) else {
                    continue;
                };
                let bx = tx * TILE as i64;
                let by = ty * TILE as i64;
                let cx = x0.max(bx) - bx;
                let cy = y0.max(by) - by;
                let cw = x1.min(bx + TILE as i64) - bx - cx;
                let ch = y1.min(by + TILE as i64) - by - cy;
                f(
                    t,
                    TileRect {
                        cx: cx as usize,
                        cy: cy as usize,
                        cw: cw as usize,
                        ch: ch as usize,
                        bx,
                        by,
                    },
                );
            }
        }
    }

    /// Read-only clip-and-iterate over allocated tiles in a document rect.
    pub fn for_each_tile_in_rect_ref(
        &self,
        x: i64,
        y: i64,
        w: i64,
        h: i64,
        mut f: impl FnMut(&Tile, TileRect),
    ) {
        let Some((x0, y0, x1, y1)) = self.clip(x, y, w, h) else {
            return;
        };
        let txa = x0.div_euclid(TILE as i64);
        let tya = y0.div_euclid(TILE as i64);
        let txb = (x1 - 1).div_euclid(TILE as i64);
        let tyb = (y1 - 1).div_euclid(TILE as i64);
        for ty in tya..=tyb {
            for tx in txa..=txb {
                let Some(i) = self.index(tx, ty) else {
                    continue;
                };
                let Some(t) = self.tiles[i].as_ref() else {
                    continue;
                };
                let bx = tx * TILE as i64;
                let by = ty * TILE as i64;
                let cx = x0.max(bx) - bx;
                let cy = y0.max(by) - by;
                let cw = x1.min(bx + TILE as i64) - bx - cx;
                let ch = y1.min(by + TILE as i64) - by - cy;
                f(
                    t,
                    TileRect {
                        cx: cx as usize,
                        cy: cy as usize,
                        cw: cw as usize,
                        ch: ch as usize,
                        bx,
                        by,
                    },
                );
            }
        }
    }

    fn clip(&self, x: i64, y: i64, w: i64, h: i64) -> Option<(i64, i64, i64, i64)> {
        let x0 = x.max(0);
        let y0 = y.max(0);
        let x1 = x.saturating_add(w).min(self.width as i64);
        let y1 = y.saturating_add(h).min(self.height as i64);
        (x0 < x1 && y0 < y1).then_some((x0, y0, x1, y1))
    }

    /// Fill a document-space rect with one RGBA byte colour.
    pub fn fill_rect(&mut self, x: i64, y: i64, w: i64, h: i64, rgba: [u8; 4]) {
        self.for_each_tile_in_rect(x, y, w, h, true, |t, r| {
            for yy in 0..r.ch {
                let mut p = ((r.cy + yy) * TILE + r.cx) * 4;
                for _ in 0..r.cw {
                    t.data[p..p + 4].copy_from_slice(&rgba);
                    p += 4;
                }
            }
            t.version = t.version.wrapping_add(1);
        });
    }

    /// Read a document-space rect into `out` (w*h*4 straight RGBA); pixels
    /// outside allocated tiles read as transparent.
    pub fn read_rect(&self, x: i64, y: i64, w: i64, h: i64, out: &mut [u8]) -> Result<(), String> {
        let need = rect_len(w, h)?;
        if out.len() < need {
            return Err("readRect: buffer too small".into());
        }
        out[..need].fill(0);
        if w <= 0 || h <= 0 {
            return Ok(());
        }
        let Some((x0, y0, x1, y1)) = self.clip(x, y, w, h) else {
            return Ok(());
        };
        let txa = x0.div_euclid(TILE as i64);
        let tya = y0.div_euclid(TILE as i64);
        let txb = (x1 - 1).div_euclid(TILE as i64);
        let tyb = (y1 - 1).div_euclid(TILE as i64);
        for ty in tya..=tyb {
            for tx in txa..=txb {
                let Some(Some(t)) = self.tiles.get(self.index(tx, ty).unwrap_or(usize::MAX)) else {
                    continue;
                };
                let bx = tx * TILE as i64;
                let by = ty * TILE as i64;
                let cx = (x0.max(bx) - bx) as usize;
                let cy = (y0.max(by) - by) as usize;
                let cw = (x1.min(bx + TILE as i64) - bx - cx as i64) as usize;
                let ch = (y1.min(by + TILE as i64) - by - cy as i64) as usize;
                for yy in 0..ch {
                    let src_row = ((cy + yy) * TILE + cx) * 4;
                    let dst_row = (((by + cy as i64 + yy as i64 - y) * w) + (bx + cx as i64 - x))
                        as usize
                        * 4;
                    if dst_row + cw * 4 <= out.len() && src_row + cw * 4 <= TILE_BYTES {
                        out[dst_row..dst_row + cw * 4]
                            .copy_from_slice(&t.data[src_row..src_row + cw * 4]);
                    }
                }
            }
        }
        Ok(())
    }

    /// Copy `src` (w*h*4 straight RGBA, row-major) into the grid at (x,y),
    /// clipped to bounds.
    pub fn write_rect(&mut self, x: i64, y: i64, w: i64, h: i64, src: &[u8]) -> Result<(), String> {
        let need = rect_len(w, h)?;
        if src.len() < need {
            return Err("writeRect: buffer too small".into());
        }
        if w <= 0 || h <= 0 {
            return Ok(());
        }
        self.for_each_tile_in_rect(x, y, w, h, true, |t, r| {
            for yy in 0..r.ch {
                let src_row = (((r.by + r.cy as i64 + yy as i64 - y) * w)
                    + (r.bx + r.cx as i64 - x)) as usize
                    * 4;
                let dst_row = ((r.cy + yy) * TILE + r.cx) * 4;
                if src_row + r.cw * 4 <= src.len() && dst_row + r.cw * 4 <= TILE_BYTES {
                    t.data[dst_row..dst_row + r.cw * 4]
                        .copy_from_slice(&src[src_row..src_row + r.cw * 4]);
                }
            }
            t.version = t.version.wrapping_add(1);
        });
        Ok(())
    }
}

fn rect_len(w: i64, h: i64) -> Result<usize, String> {
    if w < 0 || h < 0 {
        return Err("rect: bad dimensions".into());
    }
    w.checked_mul(h)
        .and_then(|n| n.checked_mul(4))
        .and_then(|n| usize::try_from(n).ok())
        .ok_or_else(|| "rect: too large".to_string())
}

/// Crop a straight-RGBA buffer of width `src_w` to an exact `w`×`h` buffer.
/// Returns a copy when the region is already exact-size.
pub fn crop_rgba(src: &[u8], src_w: usize, w: usize, h: usize) -> Vec<u8> {
    crop_rgba_at(src, src_w, 0, 0, w, h)
}

/// Crop an arbitrary region, reading only `w` bytes per row.
pub fn crop_rgba_at(src: &[u8], src_w: usize, sx: usize, sy: usize, w: usize, h: usize) -> Vec<u8> {
    let mut out = vec![0u8; w * h * 4];
    let row_bytes = w * 4;
    for row in 0..h {
        let from = ((sy + row) * src_w + sx) * 4;
        if from >= src.len() {
            break;
        }
        let end = from.saturating_add(row_bytes).min(src.len());
        let dst = row * row_bytes;
        if end > from {
            out[dst..dst + (end - from)].copy_from_slice(&src[from..end]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sparse_untouched_grid_allocates_nothing() {
        let g = TileGrid::new(2048, 2048).unwrap();
        assert_eq!(g.allocated(), 0);
    }

    #[test]
    fn fill_rect_allocates_only_intersecting_tiles() {
        let mut g = TileGrid::new(2048, 2048).unwrap();
        g.fill_rect(10, 10, 100, 100, [255, 0, 0, 255]);
        assert_eq!(g.allocated(), 1);
        g.fill_rect(250, 250, 20, 20, [0, 255, 0, 255]);
        assert_eq!(g.allocated(), 4);
    }

    #[test]
    fn fill_rect_read_rect_roundtrip() {
        let mut g = TileGrid::new(600, 600).unwrap();
        g.fill_rect(100, 100, 200, 150, [10, 20, 30, 255]);
        let mut out = vec![0u8; 200 * 150 * 4];
        g.read_rect(100, 100, 200, 150, &mut out).unwrap();
        assert_eq!(&out[..4], &[10, 20, 30, 255]);
        let last = (200 * 150 - 1) * 4;
        assert_eq!(&out[last..last + 4], &[10, 20, 30, 255]);
        let mut outside = vec![0u8; 50 * 50 * 4];
        g.read_rect(0, 0, 50, 50, &mut outside).unwrap();
        assert_eq!(&outside[..4], &[0, 0, 0, 0]);
    }

    #[test]
    fn read_rect_clips_at_grid_bounds() {
        let mut g = TileGrid::new(300, 300).unwrap();
        g.fill_rect(290, 290, 10, 10, [255, 255, 255, 255]);
        let mut out = vec![0u8; 20 * 20 * 4];
        g.read_rect(290, 290, 20, 20, &mut out).unwrap();
        assert_eq!(&out[..4], &[255, 255, 255, 255]);
        let last = (20 * 20 - 1) * 4;
        assert_eq!(&out[last..last + 4], &[0, 0, 0, 0]);
    }

    #[test]
    fn write_rect_then_read_rect_across_tile_boundary() {
        let mut g = TileGrid::new(600, 600).unwrap();
        let (w, h) = (20usize, 20usize);
        let mut src = vec![0u8; w * h * 4];
        for i in 0..w * h {
            src[i * 4] = (i % 256) as u8;
            src[i * 4 + 1] = 7;
            src[i * 4 + 2] = 200;
            src[i * 4 + 3] = 255;
        }
        g.write_rect(250, 250, w as i64, h as i64, &src).unwrap();
        let mut out = vec![0u8; w * h * 4];
        g.read_rect(250, 250, w as i64, h as i64, &mut out).unwrap();
        assert_eq!(out, src);
    }

    #[test]
    fn write_rect_clips_at_bounds() {
        let mut g = TileGrid::new(64, 64).unwrap();
        let src = vec![255u8; 10 * 10 * 4];
        g.write_rect(60, 60, 10, 10, &src).unwrap();
        let mut out = vec![0u8; 4 * 4 * 4];
        g.read_rect(60, 60, 4, 4, &mut out).unwrap();
        assert_eq!(&out[..4], &[255, 255, 255, 255]);
        assert_eq!(g.allocated(), 1);
    }

    #[test]
    fn negative_origin_rect_reads_doc_coords() {
        let mut g = TileGrid::new(TILE as i64, TILE as i64).unwrap();
        g.fill_rect(0, 0, 8, 8, [9, 9, 9, 255]);
        let mut out = vec![0u8; 16 * 16 * 4];
        g.read_rect(-8, -8, 16, 16, &mut out).unwrap();
        let p = (8 * 16 + 8) * 4;
        assert_eq!(&out[p..p + 4], &[9, 9, 9, 255]);
    }

    #[test]
    fn crop_rgba_does_not_shear_rows() {
        let mut clip = vec![0u8; 8 * 4 * 4];
        for y in 0..4usize {
            for x in 0..8usize {
                let i = (y * 8 + x) * 4;
                clip[i] = y as u8;
                clip[i + 1] = x as u8;
                clip[i + 3] = 255;
            }
        }
        let cropped = crop_rgba(&clip, 8, 4, 4);
        let mut doc = TileGrid::new(4, 4).unwrap();
        doc.write_rect(0, 0, 4, 4, &cropped).unwrap();
        let mut out = vec![0u8; 4 * 4 * 4];
        doc.read_rect(0, 0, 4, 4, &mut out).unwrap();
        for y in 0..4usize {
            for x in 0..4usize {
                let i = (y * 4 + x) * 4;
                assert_eq!(&out[i..i + 4], &[y as u8, x as u8, 0, 255]);
            }
        }
        assert_eq!(crop_rgba(&clip, 8, 4, 4).len(), 16 * 4);
    }

    #[test]
    fn read_rect_rejects_short_buffer() {
        let g = TileGrid::new(10, 10).unwrap();
        let mut out = [0u8; 3];
        assert_eq!(
            g.read_rect(0, 0, 1, 1, &mut out).unwrap_err(),
            "readRect: buffer too small"
        );
    }

    #[test]
    fn write_rect_rejects_short_buffer() {
        let mut g = TileGrid::new(10, 10).unwrap();
        assert_eq!(
            g.write_rect(0, 0, 1, 1, &[0u8; 3]).unwrap_err(),
            "writeRect: buffer too small"
        );
    }
}
