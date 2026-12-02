//! Flood-based tools: Magic Wand (colour selection) and Paint Bucket (fill).
//! Port of `src/engine/flood.ts`.

use crate::jsmath::{js_round, to_u8_clamped};
use crate::mask::{clear_masked, PixelMask, SelectionMask};
use crate::tile::TileGrid;

#[derive(Debug, Clone, Copy, Default)]
pub struct RegionOptions {
    pub tolerance: Option<i64>,
    pub contiguous: Option<bool>,
}

#[derive(Clone, Copy, Default)]
pub struct FloodOptions<'a> {
    pub tolerance: Option<i64>,
    pub contiguous: Option<bool>,
    pub mask: Option<&'a dyn PixelMask>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}

pub struct Region {
    pub map: Vec<u8>,
    pub count: u64,
    pub bbox: Option<Rect>,
}

/// Read a whole layer into a `w*h` RGBA buffer.
pub fn sample_grid(grid: &TileGrid, w: i64, h: i64) -> Result<Vec<u8>, String> {
    let mut out = vec![0u8; (w * h * 4) as usize];
    grid.read_rect(0, 0, w, h, &mut out)?;
    Ok(out)
}

/// Mark every pixel similar to the seed; returns a 0/1 map, the count and bbox.
pub fn region_map(px: &[u8], w: i64, h: i64, sx: i64, sy: i64, opts: RegionOptions) -> Region {
    let tolerance = js_round(opts.tolerance.unwrap_or(32) as f64).clamp(0.0, 255.0) as i64;
    let contiguous = opts.contiguous.unwrap_or(true);
    let mut map = vec![0u8; (w * h) as usize];
    let mut count = 0u64;
    let mut bbox: Option<Rect> = None;
    if sx < 0 || sy < 0 || sx >= w || sy >= h {
        return Region { map, count, bbox };
    }
    let pos = |i: i64| (i * 4) as usize;
    let seed = pos(sy * w + sx);
    let sr = px[seed] as i64;
    let sg = px[seed + 1] as i64;
    let sb = px[seed + 2] as i64;
    let sa = px[seed + 3] as i64;
    let like = |i: i64| -> bool {
        let o = pos(i);
        let a = px[o + 3] as i64;
        if sa == 0 {
            return a == 0;
        }
        if a == 0 || (a - sa).abs() > tolerance {
            return false;
        }
        (px[o] as i64 - sr).abs() <= tolerance
            && (px[o + 1] as i64 - sg).abs() <= tolerance
            && (px[o + 2] as i64 - sb).abs() <= tolerance
    };
    let note = |x: i64, y: i64, bbox: &mut Option<Rect>| {
        *bbox = Some(match *bbox {
            None => Rect { x, y, w: 1, h: 1 },
            Some(b) => {
                let x0 = b.x.min(x);
                let y0 = b.y.min(y);
                let x1 = (b.x + b.w).max(x + 1);
                let y1 = (b.y + b.h).max(y + 1);
                Rect {
                    x: x0,
                    y: y0,
                    w: x1 - x0,
                    h: y1 - y0,
                }
            }
        });
    };
    if !contiguous {
        for i in 0..w * h {
            if like(i) {
                map[i as usize] = 1;
                count += 1;
                note(i % w, i / w, &mut bbox);
            }
        }
        return Region { map, count, bbox };
    }
    let start = sy * w + sx;
    if !like(start) {
        return Region { map, count, bbox };
    }
    let mut stack: Vec<(i64, i64, i64)> = Vec::new();
    let mark_row =
        |x1: i64, x2: i64, y: i64, map: &mut Vec<u8>, count: &mut u64, bbox: &mut Option<Rect>| {
            let row = y * w;
            for x in x1..=x2 {
                map[(row + x) as usize] = 1;
            }
            *count += (x2 - x1 + 1) as u64;
            *bbox = Some(match *bbox {
                None => Rect {
                    x: x1,
                    y,
                    w: x2 - x1 + 1,
                    h: 1,
                },
                Some(b) => {
                    let x0 = b.x.min(x1);
                    let y0 = b.y.min(y);
                    let x1b = (b.x + b.w).max(x2 + 1);
                    let y1b = (b.y + b.h).max(y + 1);
                    Rect {
                        x: x0,
                        y: y0,
                        w: x1b - x0,
                        h: y1b - y0,
                    }
                }
            });
        };
    let mut l = sx;
    let mut r = sx;
    while l > 0 && like(sy * w + l - 1) && map[(sy * w + l - 1) as usize] == 0 {
        l -= 1;
    }
    while r < w - 1 && like(sy * w + r + 1) && map[(sy * w + r + 1) as usize] == 0 {
        r += 1;
    }
    mark_row(l, r, sy, &mut map, &mut count, &mut bbox);
    stack.push((l, r, sy));
    while let Some((x1, x2, y)) = stack.pop() {
        for ny in [y - 1, y + 1] {
            if ny < 0 || ny >= h {
                continue;
            }
            let mut x = x1;
            while x <= x2 {
                let i = ny * w + x;
                if map[i as usize] != 0 || !like(i) {
                    x += 1;
                    continue;
                }
                let mut nl = x;
                let mut nr = x;
                while nl > 0 && map[(ny * w + nl - 1) as usize] == 0 && like(ny * w + nl - 1) {
                    nl -= 1;
                }
                while nr < w - 1 && map[(ny * w + nr + 1) as usize] == 0 && like(ny * w + nr + 1) {
                    nr += 1;
                }
                mark_row(nl, nr, ny, &mut map, &mut count, &mut bbox);
                stack.push((nl, nr, ny));
                x = nr + 1;
            }
        }
    }
    Region { map, count, bbox }
}

/// Magic Wand: turn the region under (x,y) into a selection mask.
pub fn magic_wand(
    px: &[u8],
    w: i64,
    h: i64,
    x: i64,
    y: i64,
    opts: RegionOptions,
    antialias: bool,
) -> Option<(SelectionMask, Rect)> {
    let r = region_map(px, w, h, x, y, opts);
    let bbox = r.bbox?;
    if r.count == 0 {
        return None;
    }
    let mut mask = SelectionMask::new(w, h);
    mask.fill_from_map(
        &r.map,
        crate::mask::Rect {
            x: bbox.x,
            y: bbox.y,
            w: bbox.w,
            h: bbox.h,
        },
        255,
    );
    if antialias {
        let x0 = (bbox.x - 1).max(0);
        let x1 = (bbox.x + bbox.w).min(w - 1);
        let y0 = (bbox.y - 1).max(0);
        let y1 = (bbox.y + bbox.h).min(h - 1);
        for yy in y0..=y1 {
            for xx in x0..=x1 {
                let i = yy * w + xx;
                if r.map[i as usize] == 1 {
                    continue;
                }
                let near = (xx > 0 && r.map[(i - 1) as usize] == 1)
                    || (xx < w - 1 && r.map[(i + 1) as usize] == 1)
                    || (yy > 0 && r.map[(i - w) as usize] == 1)
                    || (yy < h - 1 && r.map[(i + w) as usize] == 1);
                if near {
                    mask.set_alpha(xx, yy, 128);
                }
            }
        }
    }
    Some((mask, bbox))
}

/// Paint Bucket: flood the region and fill with `color`, source-over.
pub fn flood_fill(
    grid: &mut TileGrid,
    x: i64,
    y: i64,
    color: Rgba,
    opts: FloodOptions,
) -> Option<Rect> {
    let w = grid.width() as i64;
    let h = grid.height() as i64;
    let px = sample_grid(grid, w, h).ok()?;
    let r = region_map(
        &px,
        w,
        h,
        x,
        y,
        RegionOptions {
            tolerance: opts.tolerance,
            contiguous: opts.contiguous,
        },
    );
    let bbox = r.bbox?;
    if r.count == 0 {
        return None;
    }
    let mut out = px.clone();
    for yy in 0..h {
        for xx in 0..w {
            let i = yy * w + xx;
            if r.map[i as usize] != 1 {
                continue;
            }
            let ma = opts.mask.map(|m| m.alpha_at(xx, yy)).unwrap_or(255) as f64;
            if ma == 0.0 {
                continue;
            }
            let as_ = (color.a as f64 / 255.0) * (ma / 255.0);
            if as_ <= 0.0 {
                continue;
            }
            let o = (i * 4) as usize;
            let ad = out[o + 3] as f64 / 255.0;
            let ao = as_ + ad * (1.0 - as_);
            let inv = ad * (1.0 - as_);
            let ch = |src: u8, old: u8| -> u8 {
                let v = (src as f64 * as_ + old as f64 * inv) / ao;
                if v.is_finite() && v != 0.0 {
                    to_u8_clamped(v)
                } else {
                    0
                }
            };
            out[o] = ch(color.r, out[o]);
            out[o + 1] = ch(color.g, out[o + 1]);
            out[o + 2] = ch(color.b, out[o + 2]);
            out[o + 3] = js_round(ao * 255.0) as u8;
        }
    }
    let mut region = vec![0u8; (bbox.w * bbox.h * 4) as usize];
    for yy in 0..bbox.h {
        let from = (((bbox.y + yy) * w + bbox.x) * 4) as usize;
        let to = (yy * bbox.w * 4) as usize;
        region[to..to + (bbox.w * 4) as usize]
            .copy_from_slice(&out[from..from + (bbox.w * 4) as usize]);
    }
    let _ = grid.write_rect(bbox.x, bbox.y, bbox.w, bbox.h, &region);
    Some(bbox)
}

/// Magic Eraser: the wand's region clipped to the selection, then cleared.
/// Mirrors the TypeScript signature (width/height are the canvas pair).
#[allow(clippy::too_many_arguments)]
pub fn erase_region(
    grid: &mut TileGrid,
    px: &[u8],
    w: i64,
    h: i64,
    x: i64,
    y: i64,
    opts: FloodOptions,
    antialias: bool,
) -> u64 {
    let Some((mut mask, _bbox)) = magic_wand(
        px,
        w,
        h,
        x,
        y,
        RegionOptions {
            tolerance: opts.tolerance,
            contiguous: opts.contiguous,
        },
        antialias,
    ) else {
        return 0;
    };
    let mut erased = 0u64;
    for yy in 0..h {
        for xx in 0..w {
            let a = mask.alpha_at(xx, yy);
            if a == 0 {
                continue;
            }
            let c = opts.mask.map(|m| m.alpha_at(xx, yy)).unwrap_or(255);
            if c == 0 {
                mask.set_alpha(xx, yy, 0);
                continue;
            }
            let next = js_round(a as f64 * c as f64 / 255.0) as u8;
            mask.set_alpha(xx, yy, next);
            if next > 0 {
                erased += 1;
            }
        }
    }
    if erased == 0 {
        return 0;
    }
    clear_masked(grid, &mask);
    erased
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(g: &TileGrid, x: i64, y: i64) -> [u8; 4] {
        let mut out = [0u8; 4];
        g.read_rect(x, y, 1, 1, &mut out).unwrap();
        out
    }

    fn two_tone() -> TileGrid {
        let mut g = TileGrid::new(4, 4).unwrap();
        for y in 0..4 {
            for x in 0..4 {
                let c = if x < 2 {
                    [255, 0, 0, 255]
                } else {
                    [0, 0, 255, 255]
                };
                g.fill_rect(x, y, 1, 1, c);
            }
        }
        g.fill_rect(3, 0, 1, 1, [0, 255, 0, 255]);
        g
    }

    #[test]
    fn contiguous_flood_stops_at_edge() {
        let mut g = two_tone();
        let r = flood_fill(
            &mut g,
            0,
            0,
            Rgba {
                r: 255,
                g: 255,
                b: 255,
                a: 255,
            },
            FloodOptions {
                tolerance: Some(0),
                contiguous: None,
                mask: None,
            },
        )
        .unwrap();
        assert_eq!((r.w, r.h), (2, 4));
        assert_eq!(px(&g, 0, 0), [255, 255, 255, 255]);
        assert_eq!(px(&g, 2, 0), [0, 0, 255, 255]);
    }

    #[test]
    fn non_contiguous_reaches_islands() {
        let make = || {
            let mut g = TileGrid::new(4, 4).unwrap();
            g.fill_rect(0, 0, 1, 1, [255, 0, 0, 255]);
            g.fill_rect(3, 3, 1, 1, [255, 0, 0, 255]);
            g.fill_rect(1, 1, 2, 2, [0, 0, 255, 255]);
            g
        };
        let mut near = make();
        let n = flood_fill(
            &mut near,
            0,
            0,
            Rgba {
                r: 0,
                g: 255,
                b: 0,
                a: 255,
            },
            FloodOptions {
                tolerance: Some(0),
                contiguous: Some(true),
                mask: None,
            },
        )
        .unwrap();
        assert_eq!(n.w, 1);
        let mut far = make();
        let f = flood_fill(
            &mut far,
            0,
            0,
            Rgba {
                r: 0,
                g: 255,
                b: 0,
                a: 255,
            },
            FloodOptions {
                tolerance: Some(0),
                contiguous: Some(false),
                mask: None,
            },
        )
        .unwrap();
        assert_eq!(f.w, 4);
        assert_eq!(px(&far, 3, 3), [0, 255, 0, 255]);
        assert_eq!(px(&far, 1, 1), [0, 0, 255, 255]);
    }

    #[test]
    fn tolerance_widens() {
        let make = || {
            let mut g = TileGrid::new(3, 1).unwrap();
            g.fill_rect(0, 0, 1, 1, [100, 100, 100, 255]);
            g.fill_rect(1, 0, 1, 1, [120, 120, 120, 255]);
            g.fill_rect(2, 0, 1, 1, [200, 200, 200, 255]);
            g
        };
        let mut tight = make();
        assert_eq!(
            flood_fill(
                &mut tight,
                0,
                0,
                Rgba {
                    r: 0,
                    g: 0,
                    b: 0,
                    a: 255
                },
                FloodOptions {
                    tolerance: Some(0),
                    contiguous: None,
                    mask: None
                }
            )
            .unwrap()
            .w,
            1
        );
        let mut loose = make();
        assert_eq!(
            flood_fill(
                &mut loose,
                0,
                0,
                Rgba {
                    r: 0,
                    g: 0,
                    b: 0,
                    a: 255
                },
                FloodOptions {
                    tolerance: Some(25),
                    contiguous: None,
                    mask: None
                }
            )
            .unwrap()
            .w,
            2
        );
    }

    #[test]
    fn bucket_respects_mask() {
        let mut g = TileGrid::new(4, 4).unwrap();
        g.fill_rect(0, 0, 4, 4, [255, 255, 255, 255]);
        let mut mask = SelectionMask::new(4, 4);
        mask.select_rect(1.0, 1.0, 2.0, 2.0);
        let r = flood_fill(
            &mut g,
            0,
            0,
            Rgba {
                r: 255,
                g: 0,
                b: 0,
                a: 255,
            },
            FloodOptions {
                tolerance: Some(0),
                contiguous: None,
                mask: Some(&mask),
            },
        )
        .unwrap();
        assert_eq!(r.w, 4);
        assert_eq!(px(&g, 2, 2), [255, 0, 0, 255]);
        assert_eq!(px(&g, 0, 0), [255, 255, 255, 255]);
    }

    #[test]
    fn transparent_area_fills_with_alpha() {
        let mut g = TileGrid::new(3, 3).unwrap();
        g.fill_rect(0, 0, 1, 1, [255, 0, 0, 255]);
        flood_fill(
            &mut g,
            2,
            2,
            Rgba {
                r: 0,
                g: 128,
                b: 255,
                a: 128,
            },
            FloodOptions {
                tolerance: Some(0),
                contiguous: None,
                mask: None,
            },
        )
        .unwrap();
        assert_eq!(px(&g, 2, 2)[3], 128);
        assert_eq!(px(&g, 0, 0), [255, 0, 0, 255]);
    }

    #[test]
    fn wand_selects_region() {
        let g = two_tone();
        let px4 = sample_grid(&g, 4, 4).unwrap();
        let (mask, bbox) = magic_wand(
            &px4,
            4,
            4,
            2,
            2,
            RegionOptions {
                tolerance: Some(0),
                contiguous: None,
            },
            true,
        )
        .unwrap();
        assert_eq!((bbox.x, bbox.w, bbox.h), (2, 2, 4));
        assert_eq!(mask.alpha_at(2, 0), 255);
        assert_eq!(mask.alpha_at(0, 0), 0);
    }

    #[test]
    fn wand_antialias_feathers_boundary() {
        let g = two_tone();
        let px4 = sample_grid(&g, 4, 4).unwrap();
        let (soft, _) = magic_wand(
            &px4,
            4,
            4,
            2,
            0,
            RegionOptions {
                tolerance: Some(0),
                contiguous: None,
            },
            true,
        )
        .unwrap();
        assert_eq!(soft.alpha_at(1, 0), 128);
        assert_eq!(soft.alpha_at(0, 0), 0);
        let (hard, _) = magic_wand(
            &px4,
            4,
            4,
            2,
            0,
            RegionOptions {
                tolerance: Some(0),
                contiguous: None,
            },
            false,
        )
        .unwrap();
        assert_eq!(hard.alpha_at(1, 0), 0);
    }

    #[test]
    fn outside_seed_is_null() {
        let mut g = two_tone();
        assert!(flood_fill(
            &mut g,
            -1,
            0,
            Rgba {
                r: 0,
                g: 0,
                b: 0,
                a: 255
            },
            FloodOptions::default()
        )
        .is_none());
        let px4 = sample_grid(&g, 4, 4).unwrap();
        assert!(magic_wand(&px4, 4, 4, 99, 0, RegionOptions::default(), true).is_none());
    }

    #[test]
    fn region_map_counts() {
        let g = two_tone();
        let px4 = sample_grid(&g, 4, 4).unwrap();
        let red = region_map(
            &px4,
            4,
            4,
            0,
            0,
            RegionOptions {
                tolerance: Some(0),
                contiguous: None,
            },
        );
        assert_eq!(red.count, 8);
        assert_eq!(
            red.bbox,
            Some(Rect {
                x: 0,
                y: 0,
                w: 2,
                h: 4
            })
        );
        let all = region_map(
            &px4,
            4,
            4,
            0,
            0,
            RegionOptions {
                tolerance: Some(255),
                contiguous: None,
            },
        );
        assert_eq!(all.count, 16);
        assert_eq!(
            all.bbox,
            Some(Rect {
                x: 0,
                y: 0,
                w: 4,
                h: 4
            })
        );
    }

    #[test]
    fn eraser_obeys_clip() {
        let mut grid = TileGrid::new(32, 32).unwrap();
        grid.fill_rect(0, 0, 32, 32, [200, 0, 0, 255]);
        grid.fill_rect(16, 0, 16, 32, [0, 0, 200, 255]);
        let px = sample_grid(&grid, 32, 32).unwrap();
        let mut clip = SelectionMask::new(32, 32);
        clip.select_rect(0.0, 0.0, 8.0, 32.0);
        let erased = erase_region(
            &mut grid,
            &px,
            32,
            32,
            2,
            2,
            FloodOptions {
                tolerance: Some(8),
                contiguous: None,
                mask: Some(&clip),
            },
            true,
        );
        assert!(erased > 0);
        assert_eq!(px_at(&grid, 4, 10)[3], 0);
        assert_eq!(px_at(&grid, 12, 10)[3], 255);
        assert_eq!(px_at(&grid, 24, 10), [0, 0, 200, 255]);
        assert!(!clip.is_empty());
    }

    fn px_at(g: &TileGrid, x: i64, y: i64) -> [u8; 4] {
        let mut out = [0u8; 4];
        g.read_rect(x, y, 1, 1, &mut out).unwrap();
        out
    }
}
