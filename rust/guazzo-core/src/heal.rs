//! Smart Fill / Spot Healing: patch-based inpainting.
//!
//! Port of `app/src/engine/heal.ts`. Two stages: Jacobi diffusion into the hole,
//! then exemplar patch matching from the known area, colour-corrected by the
//! mean overlap difference. Fully deterministic; noise-free.

use crate::jsmath::to_u8_clamped;
use crate::mask::PixelMask;
use crate::tile::TileGrid;

pub const TEXTURE_LIMIT: usize = 24_000;

#[derive(Clone, Copy, Debug)]
pub struct Rect4 {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct FillOptions {
    pub patch: Option<usize>,
    pub search: Option<usize>,
    pub stride: Option<usize>,
    pub smooth: Option<usize>,
    pub passes: Option<usize>,
    pub max_candidates: Option<usize>,
}

#[derive(Clone, Copy, Debug)]
struct Resolved {
    patch: usize,
    search: usize,
    stride: usize,
    smooth: usize,
    passes: usize,
    max_candidates: usize,
}

impl FillOptions {
    fn resolved(self) -> Resolved {
        Resolved {
            patch: self.patch.unwrap_or(7),
            search: self.search.unwrap_or(26),
            stride: self.stride.unwrap_or(3),
            smooth: self.smooth.unwrap_or(6),
            passes: self.passes.unwrap_or(2),
            max_candidates: self.max_candidates.unwrap_or(400),
        }
    }
}

struct Buf {
    x: i64,
    y: i64,
    w: usize,
    h: usize,
    data: Vec<u8>,
    orig: Vec<u8>,
    known: Vec<u8>,
    hole_at: Vec<u8>,
    holes: Vec<usize>,
}

fn clamp_rect(grid: &TileGrid, rect: Rect4) -> Option<Rect4> {
    let x0 = 0i64.max(rect.x);
    let y0 = 0i64.max(rect.y);
    let x1 = (grid.width() as i64).min(rect.x.saturating_add(rect.w));
    let y1 = (grid.height() as i64).min(rect.y.saturating_add(rect.h));
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some(Rect4 {
        x: x0,
        y: y0,
        w: x1 - x0,
        h: y1 - y0,
    })
}

fn has_hole(mask: &dyn PixelMask, rect: Rect4) -> bool {
    for y in rect.y..rect.y + rect.h {
        for x in rect.x..rect.x + rect.w {
            if mask.alpha_at(x, y) >= 128 {
                return true;
            }
        }
    }
    false
}

fn read_buffer(
    grid: &TileGrid,
    target: Rect4,
    pad: i64,
    mask: Option<&dyn PixelMask>,
) -> Option<Buf> {
    let gw = grid.width() as i64;
    let gh = grid.height() as i64;
    let bx = 0i64.max(target.x - pad);
    let by = 0i64.max(target.y - pad);
    let bx1 = gw.min(target.x + target.w + pad);
    let by1 = gh.min(target.y + target.h + pad);
    let w = (bx1 - bx) as usize;
    let h = (by1 - by) as usize;
    let mut data = vec![0u8; w * h * 4];
    grid.read_rect(bx, by, w as i64, h as i64, &mut data).ok()?;
    let mut known = vec![0u8; w * h];
    let mut hole_at = vec![0u8; w * h];
    let mut holes = Vec::new();
    for yy in 0..h {
        for xx in 0..w {
            let p = yy * w + xx;
            let gx = bx + xx as i64;
            let gy = by + yy as i64;
            let inside = gx >= target.x
                && gx < target.x + target.w
                && gy >= target.y
                && gy < target.y + target.h;
            let hole = inside
                && match mask {
                    Some(m) => m.alpha_at(gx, gy) > 0,
                    None => true,
                };
            if hole {
                holes.push(p);
                hole_at[p] = 1;
            } else {
                known[p] = 1;
            }
        }
    }
    Some(Buf {
        x: bx,
        y: by,
        w,
        h,
        data: data.clone(),
        orig: data,
        known,
        hole_at,
        holes,
    })
}

fn diffuse(buf: &mut Buf, passes: usize) {
    let w = buf.w;
    let h = buf.h;
    let mut filled = vec![0u8; w * h];
    for _ in 0..passes {
        let mut changed = false;
        let mut next = buf.data.clone();
        for &p in &buf.holes {
            if filled[p] != 0 {
                continue;
            }
            let x = p % w;
            let y = p / w;
            let mut sum = [0f64; 4];
            let mut n = 0u32;
            for (dx, dy) in [(-1i64, 0i64), (1, 0), (0, -1), (0, 1)] {
                let nx = x as i64 + dx;
                let ny = y as i64 + dy;
                if nx < 0 || ny < 0 || nx >= w as i64 || ny >= h as i64 {
                    continue;
                }
                let q = ny as usize * w + nx as usize;
                if buf.hole_at[q] != 0 && filled[q] == 0 {
                    continue;
                }
                let i = q * 4;
                for (c, s) in sum.iter_mut().enumerate() {
                    *s += buf.data[i + c] as f64;
                }
                n += 1;
            }
            if n == 0 {
                continue;
            }
            let i = p * 4;
            for c in 0..4 {
                next[i + c] = to_u8_clamped(sum[c] / n as f64);
            }
            filled[p] = 1;
            changed = true;
        }
        buf.data = next;
        if !changed {
            break;
        }
    }
}

struct Donor {
    x: usize,
    y: usize,
}

fn donors(buf: &Buf, patch: usize, stride: usize) -> Vec<Donor> {
    let half = (patch - 1) >> 1;
    let step = stride.max(1);
    let mut out = Vec::new();
    if buf.w <= half * 2 || buf.h <= half * 2 {
        return out;
    }
    let mut y = half;
    while y < buf.h - half {
        let mut x = half;
        while x < buf.w - half {
            let mut ok = true;
            'patch: for dy in 0..=half * 2 {
                let row = (y + dy - half) * buf.w;
                for dx in 0..=half * 2 {
                    if buf.known[row + x + dx - half] == 0 {
                        ok = false;
                        break 'patch;
                    }
                }
            }
            if ok {
                out.push(Donor { x, y });
            }
            x += step;
        }
        y += step;
    }
    out
}

fn hole_order(buf: &Buf) -> Vec<usize> {
    let n = buf.w * buf.h;
    let mut dist = vec![-1i32; n];
    let mut queue: Vec<usize> = Vec::with_capacity(n);
    for (p, &hole) in buf.hole_at.iter().enumerate() {
        if hole == 0 {
            dist[p] = 0;
            queue.push(p);
        }
    }
    let mut qi = 0;
    while qi < queue.len() {
        let p = queue[qi];
        qi += 1;
        let x = p % buf.w;
        let y = p / buf.w;
        let d = dist[p];
        for (dx, dy) in [(-1i64, 0i64), (1, 0), (0, -1), (0, 1)] {
            let nx = x as i64 + dx;
            let ny = y as i64 + dy;
            if nx < 0 || ny < 0 || nx >= buf.w as i64 || ny >= buf.h as i64 {
                continue;
            }
            let q = ny as usize * buf.w + nx as usize;
            if dist[q] != -1 {
                continue;
            }
            dist[q] = d + 1;
            queue.push(q);
        }
    }
    let mut holes: Vec<usize> = buf.holes.iter().copied().filter(|&p| dist[p] > 0).collect();
    holes.sort_by_key(|&p| dist[p]);
    holes
}

fn synthesize(buf: &mut Buf, o: Resolved) {
    let patch = o.patch.max(3) | 1;
    let half = (patch - 1) >> 1;
    let w = buf.w;
    let h = buf.h;
    let pool = donors(buf, patch, o.stride);
    if pool.is_empty() {
        return;
    }
    let order = hole_order(buf);
    if order.is_empty() {
        return;
    }
    let mut filled = buf.known.clone();
    let src = buf.data.clone();

    let budget = 24.max(pool.len().min(o.max_candidates));
    let step_c = pool.len() as f64 / budget as f64;
    let mut pick = Vec::with_capacity(budget);
    for i in 0..budget {
        let idx = (i as f64 * step_c).floor() as usize;
        pick.push(&pool[idx.min(pool.len() - 1)]);
    }

    for &p in &order {
        let px = p % w;
        let py = p / w;
        if px < half || py < half || px + half >= w || py + half >= h {
            filled[p] = 1;
            continue;
        }
        let mut best: Option<usize> = None;
        let mut best_err = f64::INFINITY;
        for (ci, d) in pick.iter().enumerate() {
            let mut err = 0f64;
            'scan: for dy in 0..=half * 2 {
                let t_row = (py + dy - half) * w;
                let d_row = (d.y + dy - half) * w;
                for dx in 0..=half * 2 {
                    let tq = t_row + px + dx - half;
                    if filled[tq] == 0 {
                        continue;
                    }
                    let di = (d_row + d.x + dx - half) * 4;
                    let ti = tq * 4;
                    let dr = buf.data[ti] as f64 - src[di] as f64;
                    let dg = buf.data[ti + 1] as f64 - src[di + 1] as f64;
                    let db = buf.data[ti + 2] as f64 - src[di + 2] as f64;
                    err += dr * dr + dg * dg + db * db;
                    if err >= best_err {
                        break 'scan;
                    }
                }
            }
            if err < best_err {
                best_err = err;
                best = Some(ci);
            }
        }
        let Some(bi) = best else {
            filled[p] = 1;
            continue;
        };
        let donor = pick[bi];

        let mut sum = [0f64; 3];
        let mut n = 0u32;
        for dy in 0..=half * 2 {
            let t_row = (py + dy - half) * w;
            let d_row = (donor.y + dy - half) * w;
            for dx in 0..=half * 2 {
                let tq = t_row + px + dx - half;
                if filled[tq] == 0 {
                    continue;
                }
                let di = (d_row + donor.x + dx - half) * 4;
                let ti = tq * 4;
                for c in 0..3 {
                    sum[c] += buf.data[ti + c] as f64 - src[di + c] as f64;
                }
                n += 1;
            }
        }
        let off = if n > 0 {
            [sum[0] / n as f64, sum[1] / n as f64, sum[2] / n as f64]
        } else {
            [0.0; 3]
        };

        let di = (donor.y * w + donor.x) * 4;
        let ti = p * 4;
        for c in 0..3 {
            buf.data[ti + c] = to_u8_clamped(src[di + c] as f64 + off[c]);
        }
        // Keep the hole's own alpha, exactly as the original does.
        filled[p] = 1;
    }

    for _ in 1..o.passes.max(1) {
        let copy = buf.data.clone();
        for &p in &order {
            let px = p % w;
            let py = p / w;
            let mut sum = [0f64; 3];
            let mut n = 0u32;
            for dy in -1i64..=1 {
                let ny = py as i64 + dy;
                if ny < 0 || ny >= h as i64 {
                    continue;
                }
                for dx in -1i64..=1 {
                    let nx = px as i64 + dx;
                    if nx < 0 || nx >= w as i64 {
                        continue;
                    }
                    let i = (ny as usize * w + nx as usize) * 4;
                    for c in 0..3 {
                        sum[c] += copy[i + c] as f64;
                    }
                    n += 1;
                }
            }
            if n == 0 {
                continue;
            }
            let i = p * 4;
            for c in 0..3 {
                buf.data[i + c] = to_u8_clamped((copy[i + c] as f64 + sum[c] / n as f64) / 2.0);
            }
        }
    }
}

fn feather_blend(buf: &mut Buf, mask: Option<&dyn PixelMask>) {
    let Some(mask) = mask else { return };
    let w = buf.w;
    for &p in &buf.holes {
        let x = p % w;
        let y = p / w;
        let a = mask.alpha_at(buf.x + x as i64, buf.y + y as i64) as f64 / 255.0;
        if a >= 0.999 {
            continue;
        }
        let i = p * 4;
        for c in 0..4 {
            let orig = buf.orig[i + c] as f64;
            let filled = buf.data[i + c] as f64;
            buf.data[i + c] = to_u8_clamped(orig + (filled - orig) * a);
        }
    }
}

/// Fill the hole described by `mask` inside `rect`. Returns the touched rect.
pub fn content_aware_fill(
    grid: &mut TileGrid,
    rect: Rect4,
    mask: Option<&dyn PixelMask>,
    opts: FillOptions,
) -> Option<Rect4> {
    let target = clamp_rect(grid, rect)?;
    if let Some(m) = mask {
        if !has_hole(m, target) {
            return None;
        }
    }
    let o = opts.resolved();
    let pad = 4i64.max(o.search as i64);
    let mut buf = read_buffer(grid, target, pad, mask)?;
    if buf.holes.is_empty() {
        return None;
    }
    diffuse(&mut buf, o.smooth.max(1));
    if buf.holes.len() <= TEXTURE_LIMIT {
        synthesize(&mut buf, o);
    }
    feather_blend(&mut buf, mask);
    grid.write_rect(buf.x, buf.y, buf.w as i64, buf.h as i64, &buf.data)
        .ok()?;
    Some(target)
}

/// Spot healing: the same engine tuned for small, brush-shaped blemishes.
pub fn spot_heal(
    grid: &mut TileGrid,
    rect: Rect4,
    mask: Option<&dyn PixelMask>,
    opts: FillOptions,
) -> Option<Rect4> {
    let merged = FillOptions {
        patch: opts.patch.or(Some(5)),
        search: opts.search.or(Some(20)),
        stride: opts.stride.or(Some(2)),
        smooth: opts.smooth.or(Some(4)),
        passes: opts.passes.or(Some(2)),
        max_candidates: opts.max_candidates,
    };
    content_aware_fill(grid, rect, mask, merged)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mask::SelectionMask;

    fn grid(w: i64, h: i64, rgba: [u8; 4]) -> TileGrid {
        let mut g = TileGrid::new(w, h).unwrap();
        g.fill_rect(0, 0, w, h, rgba);
        g
    }

    fn px(g: &TileGrid, x: i64, y: i64) -> [u8; 4] {
        let mut out = [0u8; 4];
        g.read_rect(x, y, 1, 1, &mut out).unwrap();
        out
    }

    #[test]
    fn flat_colour_hole_is_refilled() {
        let mut g = grid(80, 80, [90, 140, 200, 255]);
        g.fill_rect(30, 30, 14, 14, [0, 0, 0, 255]);
        let mut hole = SelectionMask::new(80, 80);
        hole.select_rect(30.0, 30.0, 14.0, 14.0);
        assert!(content_aware_fill(
            &mut g,
            Rect4 {
                x: 30,
                y: 30,
                w: 14,
                h: 14
            },
            Some(&hole),
            FillOptions::default()
        )
        .is_some());
        let [r, gg, b, a] = px(&g, 36, 36);
        assert!(
            (r as i64 - 90).abs() < 6 && (gg as i64 - 140).abs() < 6 && (b as i64 - 200).abs() < 6,
            "centre {r},{gg},{b}"
        );
        assert_eq!(a, 255);
    }

    #[test]
    fn outside_hole_is_untouched() {
        let mut g = grid(64, 64, [30, 60, 90, 255]);
        g.fill_rect(20, 20, 10, 10, [255, 255, 255, 255]);
        let mut before = vec![0u8; 64 * 64 * 4];
        g.read_rect(0, 0, 64, 64, &mut before).unwrap();
        let mut mask = SelectionMask::new(64, 64);
        mask.select_rect(20.0, 20.0, 10.0, 10.0);
        content_aware_fill(
            &mut g,
            Rect4 {
                x: 20,
                y: 20,
                w: 10,
                h: 10,
            },
            Some(&mask),
            FillOptions::default(),
        )
        .unwrap();
        let mut after = vec![0u8; 64 * 64 * 4];
        g.read_rect(0, 0, 64, 64, &mut after).unwrap();
        for i in (0..before.len()).step_by(4) {
            let x = (i / 4) as i64 % 64;
            let y = (i / 4) as i64 / 64;
            if (20..30).contains(&x) && (20..30).contains(&y) {
                continue;
            }
            assert_eq!(&after[i..i + 4], &before[i..i + 4], "pixel {x},{y}");
        }
    }

    #[test]
    fn gradient_bar_is_repaired() {
        let mut g = TileGrid::new(60, 60).unwrap();
        for y in 0..60 {
            g.fill_rect(
                0,
                y,
                60,
                1,
                [(y * 4) as u8, (y * 4) as u8, (y * 4) as u8, 255],
            );
        }
        g.fill_rect(20, 25, 20, 10, [0, 0, 0, 255]);
        let mut mask = SelectionMask::new(60, 60);
        mask.select_rect(20.0, 25.0, 20.0, 10.0);
        content_aware_fill(
            &mut g,
            Rect4 {
                x: 20,
                y: 25,
                w: 20,
                h: 10,
            },
            Some(&mask),
            FillOptions::default(),
        )
        .unwrap();
        for y in [26i64, 29, 33] {
            let v = px(&g, 30, y)[1] as i64;
            assert!((v - y * 4).abs() < 24, "row {y} filled {v}");
        }
    }

    #[test]
    fn whole_grid_terminates() {
        let mut g = grid(40, 40, [12, 34, 56, 255]);
        let mut mask = SelectionMask::new(40, 40);
        mask.select_rect(0.0, 0.0, 40.0, 40.0);
        assert!(content_aware_fill(
            &mut g,
            Rect4 {
                x: 0,
                y: 0,
                w: 40,
                h: 40
            },
            Some(&mask),
            FillOptions::default()
        )
        .is_some());
        let [r, gg, b, _] = px(&g, 20, 20);
        let _ = (r, gg, b);
    }

    #[test]
    fn empty_selection_does_nothing() {
        let mut g = grid(32, 32, [200, 100, 50, 255]);
        let mask = SelectionMask::new(32, 32);
        assert!(content_aware_fill(
            &mut g,
            Rect4 {
                x: 4,
                y: 4,
                w: 10,
                h: 10
            },
            Some(&mask),
            FillOptions::default()
        )
        .is_none());
    }

    #[test]
    fn off_canvas_rect_does_nothing() {
        let mut g = grid(32, 32, [10, 20, 30, 255]);
        assert!(content_aware_fill(
            &mut g,
            Rect4 {
                x: 500,
                y: 500,
                w: 10,
                h: 10
            },
            None,
            FillOptions::default()
        )
        .is_none());
    }

    #[test]
    fn no_mask_repairs_whole_rect() {
        let mut g = grid(50, 50, [60, 120, 180, 255]);
        g.fill_rect(10, 10, 8, 8, [0, 0, 0, 255]);
        content_aware_fill(
            &mut g,
            Rect4 {
                x: 10,
                y: 10,
                w: 8,
                h: 8,
            },
            None,
            FillOptions::default(),
        )
        .unwrap();
        let [r, gg, b, _] = px(&g, 14, 14);
        assert!(
            (r as i64 - 60).abs() < 8 && (gg as i64 - 120).abs() < 8 && (b as i64 - 180).abs() < 8
        );
    }

    fn build_deterministic() -> TileGrid {
        let mut g = TileGrid::new(70, 70).unwrap();
        for y in 0..70 {
            g.fill_rect(
                0,
                y,
                70,
                1,
                [((y * 3) % 255) as u8, 90, (180 - y) as u8, 255],
            );
        }
        g.fill_rect(25, 25, 16, 16, [255, 0, 0, 255]);
        let mut mask = SelectionMask::new(70, 70);
        mask.select_rect(25.0, 25.0, 16.0, 16.0);
        content_aware_fill(
            &mut g,
            Rect4 {
                x: 25,
                y: 25,
                w: 16,
                h: 16,
            },
            Some(&mask),
            FillOptions::default(),
        )
        .unwrap();
        g
    }

    #[test]
    fn fill_is_deterministic() {
        let mut a = vec![0u8; 70 * 70 * 4];
        build_deterministic()
            .read_rect(0, 0, 70, 70, &mut a)
            .unwrap();
        let mut b = vec![0u8; 70 * 70 * 4];
        build_deterministic()
            .read_rect(0, 0, 70, 70, &mut b)
            .unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn transparent_stays_transparent() {
        let mut g = TileGrid::new(40, 40).unwrap();
        g.fill_rect(0, 20, 40, 1, [0, 0, 0, 255]);
        let mut mask = SelectionMask::new(40, 40);
        mask.select_rect(18.0, 8.0, 4.0, 4.0);
        content_aware_fill(
            &mut g,
            Rect4 {
                x: 18,
                y: 8,
                w: 4,
                h: 4,
            },
            Some(&mask),
            FillOptions {
                search: Some(16),
                ..Default::default()
            },
        )
        .unwrap();
        let [r, gg, b, a] = px(&g, 20, 10);
        assert!(a == 0 || (r == gg && gg == b), "got {r},{gg},{b},{a}");
    }

    #[test]
    fn spot_heal_repairs_speck() {
        let mut g = grid(48, 48, [120, 120, 120, 255]);
        g.fill_rect(20, 21, 5, 5, [250, 10, 10, 255]);
        let mut brush = SelectionMask::new(48, 48);
        brush.select_ellipse(19.0, 20.0, 8.0, 8.0);
        assert!(spot_heal(
            &mut g,
            Rect4 {
                x: 18,
                y: 19,
                w: 10,
                h: 10
            },
            Some(&brush),
            FillOptions::default()
        )
        .is_some());
        let [r, gg, b, _] = px(&g, 22, 23);
        assert!(
            (r as i64 - 120).abs() < 12
                && (gg as i64 - 120).abs() < 12
                && (b as i64 - 120).abs() < 12,
            "got {r},{gg},{b}"
        );
    }

    #[test]
    fn smooth_gradient_carries() {
        let mut g = TileGrid::new(120, 120).unwrap();
        for y in 0..120 {
            g.fill_rect(
                0,
                y,
                120,
                1,
                [(y * 2) as u8, (y * 2) as u8, (y * 2) as u8, 255],
            );
        }
        g.fill_rect(40, 40, 24, 24, [0, 0, 0, 255]);
        let mut mask = SelectionMask::new(120, 120);
        mask.select_rect(40.0, 40.0, 24.0, 24.0);
        content_aware_fill(
            &mut g,
            Rect4 {
                x: 40,
                y: 40,
                w: 24,
                h: 24,
            },
            Some(&mask),
            FillOptions::default(),
        )
        .unwrap();
        let values: Vec<i64> = (42..62).map(|y| px(&g, 52, y)[1] as i64).collect();
        assert!(
            values[values.len() - 1] - values[0] > 18,
            "gradient lost: {values:?}"
        );
        let drops = values.windows(2).filter(|w| w[1] < w[0] - 3).count();
        assert!(drops <= 2, "gradient inverted {drops} times: {values:?}");
    }

    #[test]
    fn vertical_edge_continues() {
        let mut g = TileGrid::new(96, 96).unwrap();
        g.fill_rect(0, 0, 48, 96, [20, 20, 20, 255]);
        g.fill_rect(48, 0, 48, 96, [235, 235, 235, 255]);
        g.fill_rect(36, 36, 24, 24, [128, 128, 128, 255]);
        let mut mask = SelectionMask::new(96, 96);
        mask.select_rect(36.0, 36.0, 24.0, 24.0);
        content_aware_fill(
            &mut g,
            Rect4 {
                x: 36,
                y: 36,
                w: 24,
                h: 24,
            },
            Some(&mask),
            FillOptions::default(),
        )
        .unwrap();
        assert!(px(&g, 42, 48)[0] < 110);
        assert!(px(&g, 56, 48)[0] > 140);
    }

    #[test]
    fn texture_survives() {
        let mut g = TileGrid::new(96, 96).unwrap();
        for y in 0..96 {
            for x in 0..96 {
                let v = if ((x >> 2) + (y >> 2)) % 2 == 0 {
                    40
                } else {
                    210
                };
                g.fill_rect(x, y, 1, 1, [v, v, v, 255]);
            }
        }
        g.fill_rect(36, 36, 20, 20, [0, 0, 0, 255]);
        let mut mask = SelectionMask::new(96, 96);
        mask.select_rect(36.0, 36.0, 20.0, 20.0);
        content_aware_fill(
            &mut g,
            Rect4 {
                x: 36,
                y: 36,
                w: 20,
                h: 20,
            },
            Some(&mask),
            FillOptions::default(),
        )
        .unwrap();
        let mut vals = Vec::new();
        for y in 38..54 {
            for x in 38..54 {
                vals.push(px(&g, x, y)[0] as f64);
            }
        }
        let mean = vals.iter().sum::<f64>() / vals.len() as f64;
        let sd = (vals.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / vals.len() as f64).sqrt();
        assert!(sd > 45.0, "texture collapsed, sd {sd}");
    }

    #[test]
    fn soft_edge_feathers() {
        let mut g = TileGrid::new(64, 64).unwrap();
        for y in 0..64 {
            for x in 0..64 {
                g.fill_rect(x, y, 1, 1, [90, 120, 150, 255]);
            }
        }
        g.fill_rect(28, 28, 8, 8, [10, 10, 10, 255]);
        let mut mask = SelectionMask::new(64, 64);
        for y in 26..38 {
            for x in 26..38 {
                let d = ((x as f64 - 31.5).abs()).max((y as f64 - 31.5).abs());
                let a = if d <= 2.0 {
                    255
                } else if d <= 4.0 {
                    128
                } else {
                    0
                };
                mask.set_alpha(x, y, a);
            }
        }
        spot_heal(
            &mut g,
            Rect4 {
                x: 26,
                y: 26,
                w: 12,
                h: 12,
            },
            Some(&mask),
            FillOptions::default(),
        )
        .unwrap();
        assert!(px(&g, 32, 32)[0] > 60);
        assert!(px(&g, 26, 32)[0] > 20);
        assert_eq!(px(&g, 24, 32)[0], 90);
    }
}
