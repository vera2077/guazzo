//! Classic neighbour-pixel filters, applied in place to a rect of a TileGrid.
//! Port of `src/engine/filter.ts`.

use crate::brushsettings::brush_random;
use crate::jsmath::{js_round, to_u8_clamped};
use crate::mask::PixelMask;
use crate::tile::TileGrid;
use crate::TILE;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterKind {
    Blur,
    Sharpen,
    Unsharp,
    Noise,
    Pixelate,
}

#[derive(Debug, Clone, Copy)]
pub struct FilterOptions {
    pub kind: FilterKind,
    pub amount: f64,
}

fn premultiply(src: &[u8], dst: &mut [f32]) {
    for i in (0..src.len()).step_by(4) {
        let a = src[i + 3] as f64 / 255.0;
        dst[i] = (src[i] as f64 * a) as f32;
        dst[i + 1] = (src[i + 1] as f64 * a) as f32;
        dst[i + 2] = (src[i + 2] as f64 * a) as f32;
        dst[i + 3] = src[i + 3] as f32;
    }
}

fn unpremultiply(src: &[f32], dst: &mut [u8]) {
    for i in (0..dst.len()).step_by(4) {
        let a = src[i + 3] as f64;
        dst[i + 3] = to_u8_clamped(a);
        if a <= 0.001 {
            dst[i] = 0;
            dst[i + 1] = 0;
            dst[i + 2] = 0;
        } else {
            let s = 255.0 / a;
            dst[i] = to_u8_clamped(src[i] as f64 * s);
            dst[i + 1] = to_u8_clamped(src[i + 1] as f64 * s);
            dst[i + 2] = to_u8_clamped(src[i + 2] as f64 * s);
        }
    }
}

fn gaussian_kernel(sigma: f64) -> Vec<f32> {
    let r = 1i64.max((3.0 * sigma).ceil() as i64);
    let mut k = vec![0f32; (2 * r + 1) as usize];
    let mut sum = 0.0f64;
    for i in -r..=r {
        let v = (-(i * i) as f64 / (2.0 * sigma * sigma)).exp();
        k[(i + r) as usize] = v as f32;
        sum += v;
    }
    for v in k.iter_mut() {
        *v = (*v as f64 / sum) as f32;
    }
    k
}

/// Separable gaussian blur over a premultiplied float buffer (in place).
fn blur_float(buf: &mut [f32], w: usize, h: usize, sigma: f64) {
    let k = gaussian_kernel(sigma);
    let r = ((k.len() - 1) / 2) as i64;
    let mut tmp = vec![0f32; buf.len()];
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let mut a = [0f64; 4];
            for (ki, kv) in k.iter().enumerate() {
                let sx = (x as i64 + ki as i64 - r).clamp(0, w as i64 - 1) as usize;
                let q = (row + sx) * 4;
                for c in 0..4 {
                    a[c] += buf[q + c] as f64 * *kv as f64;
                }
            }
            let p = (row + x) * 4;
            for c in 0..4 {
                tmp[p + c] = a[c] as f32;
            }
        }
    }
    for y in 0..h {
        for x in 0..w {
            let mut a = [0f64; 4];
            for (ki, kv) in k.iter().enumerate() {
                let sy = (y as i64 + ki as i64 - r).clamp(0, h as i64 - 1) as usize;
                let q = (sy * w + x) * 4;
                for c in 0..4 {
                    a[c] += tmp[q + c] as f64 * *kv as f64;
                }
            }
            let p = (y * w + x) * 4;
            for c in 0..4 {
                buf[p + c] = a[c] as f32;
            }
        }
    }
}

pub fn apply_filter(
    grid: &mut TileGrid,
    x: i64,
    y: i64,
    w: i64,
    h: i64,
    o: FilterOptions,
    mask: Option<&dyn PixelMask>,
) {
    let x0 = 0.max(x);
    let y0 = 0.max(y);
    let x1 = (grid.width() as i64).min(x + w);
    let y1 = (grid.height() as i64).min(y + h);
    let rw = x1 - x0;
    let rh = y1 - y0;
    if rw <= 0 || rh <= 0 {
        return;
    }
    if o.kind == FilterKind::Noise {
        let mut rand = brush_random(0x9e37_79b9);
        grid.for_each_tile_in_rect(x0, y0, rw, rh, false, |t, r| {
            for yy in 0..r.ch {
                for xx in 0..r.cw {
                    let doc_x = r.bx + r.cx as i64 + xx as i64;
                    let doc_y = r.by + r.cy as i64 + yy as i64;
                    if doc_x < x0 || doc_x >= x1 || doc_y < y0 || doc_y >= y1 {
                        continue;
                    }
                    let p = ((r.cy + yy) * TILE + r.cx + xx) * 4;
                    if t.data[p + 3] == 0 {
                        continue;
                    }
                    let mut n = js_round((rand() * 2.0 - 1.0) * o.amount);
                    if let Some(m) = mask {
                        let ma = m.alpha_at(doc_x, doc_y);
                        if ma == 0 {
                            continue;
                        }
                        n = n * ma as f64 / 255.0;
                    }
                    t.data[p] = to_u8_clamped(t.data[p] as f64 + n);
                    t.data[p + 1] = to_u8_clamped(t.data[p + 1] as f64 + n);
                    t.data[p + 2] = to_u8_clamped(t.data[p + 2] as f64 + n);
                }
            }
            t.version = t.version.wrapping_add(1);
        });
        return;
    }

    if o.kind == FilterKind::Pixelate {
        let size = 2i64.max(js_round(o.amount) as i64);
        let mut src = vec![0u8; (rw * rh * 4) as usize];
        if grid.read_rect(x0, y0, rw, rh, &mut src).is_err() {
            return;
        }
        let mut dst = vec![0u8; src.len()];
        let mut by = 0;
        while by < rh {
            let mut bx = 0;
            while bx < rw {
                let mut sr = 0f64;
                let mut sg = 0f64;
                let mut sb = 0f64;
                let mut sa = 0f64;
                let ye = (by + size).min(rh);
                let xe = (bx + size).min(rw);
                for yy in by..ye {
                    for xx in bx..xe {
                        let p = ((yy * rw + xx) * 4) as usize;
                        let a = src[p + 3] as f64;
                        sr += src[p] as f64 * a;
                        sg += src[p + 1] as f64 * a;
                        sb += src[p + 2] as f64 * a;
                        sa += a;
                    }
                }
                let nx = xe - bx;
                let ny = ye - by;
                let a = sa / (nx * ny) as f64;
                let (r, g, b) = if sa > 0.0 {
                    (sr / sa, sg / sa, sb / sa)
                } else {
                    (0.0, 0.0, 0.0)
                };
                for yy in by..ye {
                    for xx in bx..xe {
                        let p = ((yy * rw + xx) * 4) as usize;
                        dst[p] = to_u8_clamped(r);
                        dst[p + 1] = to_u8_clamped(g);
                        dst[p + 2] = to_u8_clamped(b);
                        dst[p + 3] = to_u8_clamped(a);
                    }
                }
                bx += size;
            }
            by += size;
        }
        if let Some(m) = mask {
            for yy in 0..rh {
                for xx in 0..rw {
                    let ma = m.alpha_at(x0 + xx, y0 + yy);
                    if ma == 255 {
                        continue;
                    }
                    let k = ma as f64 / 255.0;
                    let p = ((yy * rw + xx) * 4) as usize;
                    for c in 0..4 {
                        dst[p + c] = to_u8_clamped(
                            src[p + c] as f64 + (dst[p + c] as f64 - src[p + c] as f64) * k,
                        );
                    }
                }
            }
        }
        let _ = grid.write_rect(x0, y0, rw, rh, &dst);
        return;
    }

    let sigma = match o.kind {
        FilterKind::Blur => 0.3f64.max(o.amount),
        FilterKind::Unsharp => 1.5,
        _ => 1.0,
    };
    let r = match o.kind {
        FilterKind::Blur => 1i64.max((3.0 * sigma).ceil() as i64),
        FilterKind::Unsharp => 5,
        _ => 1,
    };
    let ex = 0.max(x0 - r);
    let ey = 0.max(y0 - r);
    let ex1 = (grid.width() as i64).min(x1 + r);
    let ey1 = (grid.height() as i64).min(y1 + r);
    let ew = ex1 - ex;
    let eh = ey1 - ey;
    let mut src = vec![0u8; (ew * eh * 4) as usize];
    if grid.read_rect(ex, ey, ew, eh, &mut src).is_err() {
        return;
    }
    let mut buf = vec![0f32; (ew * eh * 4) as usize];
    premultiply(&src, &mut buf);
    if o.kind == FilterKind::Blur {
        blur_float(&mut buf, ew as usize, eh as usize, sigma);
    } else if o.kind == FilterKind::Unsharp {
        let mut blurred = buf.clone();
        blur_float(&mut blurred, ew as usize, eh as usize, sigma);
        let k = o.amount / 50.0;
        for i in (0..buf.len()).step_by(4) {
            for c in 0..3 {
                buf[i + c] =
                    (buf[i + c] as f64 + (buf[i + c] as f64 - blurred[i + c] as f64) * k) as f32;
            }
        }
    } else {
        let k = o.amount / 25.0;
        let mut tmp = vec![0f32; buf.len()];
        let at =
            |sx: usize, sy: usize, c: usize| -> f64 { buf[(sy * ew as usize + sx) * 4 + c] as f64 };
        for y in 0..eh as usize {
            for x in 0..ew as usize {
                let xm = x.saturating_sub(1);
                let xp = (x + 1).min(ew as usize - 1);
                let ym = y.saturating_sub(1);
                let yp = (y + 1).min(eh as usize - 1);
                for c in 0..3 {
                    let center = at(x, y, c);
                    tmp[(y * ew as usize + x) * 4 + c] = ((1.0 + 4.0 * k) * center
                        - k * (at(xm, y, c) + at(xp, y, c) + at(x, ym, c) + at(x, yp, c)))
                        as f32;
                }
                tmp[(y * ew as usize + x) * 4 + 3] = at(x, y, 3) as f32;
            }
        }
        buf = tmp;
    }
    let mut frect = vec![0f32; (rw * rh * 4) as usize];
    for yy in 0..rh {
        let src_row = ((yy + (y0 - ey)) * ew + (x0 - ex)) * 4;
        frect[(yy * rw * 4) as usize..((yy + 1) * rw * 4) as usize]
            .copy_from_slice(&buf[src_row as usize..(src_row + rw * 4) as usize]);
    }
    let mut out = vec![0u8; (rw * rh * 4) as usize];
    unpremultiply(&frect, &mut out);
    if let Some(m) = mask {
        let mut before = vec![0u8; (rw * rh * 4) as usize];
        if grid.read_rect(x0, y0, rw, rh, &mut before).is_err() {
            return;
        }
        for yy in 0..rh {
            for xx in 0..rw {
                let ma = m.alpha_at(x0 + xx, y0 + yy);
                if ma == 255 {
                    continue;
                }
                let k = ma as f64 / 255.0;
                let p = ((yy * rw + xx) * 4) as usize;
                for c in 0..4 {
                    out[p + c] = to_u8_clamped(
                        before[p + c] as f64 + (out[p + c] as f64 - before[p + c] as f64) * k,
                    );
                }
            }
        }
    }
    let _ = grid.write_rect(x0, y0, rw, rh, &out);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: i64, h: i64, rgba: [u8; 4]) -> TileGrid {
        let mut g = TileGrid::new(w, h).unwrap();
        g.fill_rect(0, 0, w, h, rgba);
        g
    }

    fn px(g: &TileGrid, x: i64, y: i64) -> [u8; 4] {
        let mut out = [0u8; 4];
        g.read_rect(x, y, 1, 1, &mut out).unwrap();
        out
    }

    fn read_all(g: &TileGrid, w: i64, h: i64) -> Vec<u8> {
        let mut out = vec![0u8; (w * h * 4) as usize];
        g.read_rect(0, 0, w, h, &mut out).unwrap();
        out
    }

    #[test]
    fn uniform_blur_is_noop() {
        let mut g = solid(32, 32, [120, 130, 140, 255]);
        apply_filter(
            &mut g,
            0,
            0,
            32,
            32,
            FilterOptions {
                kind: FilterKind::Blur,
                amount: 4.0,
            },
            None,
        );
        for c in read_all(&g, 32, 32).chunks_exact(4) {
            assert_eq!(c, [120, 130, 140, 255]);
        }
    }

    #[test]
    fn blur_matches_reference() {
        let (w, h, sigma) = (21i64, 9i64, 2.0f64);
        let mut g = TileGrid::new(w, h).unwrap();
        for y in 0..h {
            for x in 0..w {
                g.fill_rect(
                    x,
                    y,
                    1,
                    1,
                    [
                        ((x * 37 + y * 11) & 255) as u8,
                        ((x * 13 + y * 59) & 255) as u8,
                        ((x * 71 + y * 7) & 255) as u8,
                        255,
                    ],
                );
            }
        }
        let before = read_all(&g, w, h);
        let reference = slow_clamped_blur(&before, w as usize, h as usize, sigma);
        apply_filter(
            &mut g,
            0,
            0,
            w,
            h,
            FilterOptions {
                kind: FilterKind::Blur,
                amount: sigma,
            },
            None,
        );
        assert_eq!(read_all(&g, w, h), reference);
    }

    fn slow_clamped_blur(src: &[u8], w: usize, h: usize, sigma: f64) -> Vec<u8> {
        let r = 1i64.max((3.0 * sigma).ceil() as i64);
        let mut k = vec![0f32; (2 * r + 1) as usize];
        let mut sum = 0f64;
        for i in -r..=r {
            let v = (-(i * i) as f64 / (2.0 * sigma * sigma)).exp();
            k[(i + r) as usize] = v as f32;
            sum += v;
        }
        for v in k.iter_mut() {
            *v = (*v as f64 / sum) as f32;
        }
        let mut tmp = vec![0f32; src.len()];
        for y in 0..h {
            for x in 0..w {
                for c in 0..4 {
                    let mut acc = 0f64;
                    for i in -r..=r {
                        let sx = (x as i64 + i).clamp(0, w as i64 - 1) as usize;
                        acc += src[(y * w + sx) * 4 + c] as f64 * k[(i + r) as usize] as f64;
                    }
                    tmp[(y * w + x) * 4 + c] = acc as f32;
                }
            }
        }
        let mut out = vec![0u8; src.len()];
        for y in 0..h {
            for x in 0..w {
                for c in 0..4 {
                    let mut acc = 0f64;
                    for i in -r..=r {
                        let sy = (y as i64 + i).clamp(0, h as i64 - 1) as usize;
                        acc += tmp[(sy * w + x) * 4 + c] as f64 * k[(i + r) as usize] as f64;
                    }
                    out[(y * w + x) * 4 + c] = to_u8_clamped(acc);
                }
            }
        }
        out
    }

    #[test]
    fn impulse_blur_symmetric() {
        let mut g = solid(21, 21, [0, 0, 0, 255]);
        g.fill_rect(10, 10, 1, 1, [255, 0, 0, 255]);
        apply_filter(
            &mut g,
            0,
            0,
            21,
            21,
            FilterOptions {
                kind: FilterKind::Blur,
                amount: 2.0,
            },
            None,
        );
        let c = px(&g, 10, 10)[0];
        let right = px(&g, 13, 10)[0];
        let down = px(&g, 10, 13)[0];
        let diag = px(&g, 13, 13)[0];
        assert!(c > 0 && c < 255);
        assert!(right > 0);
        assert_eq!(right, down);
        assert!(right > diag);
    }

    #[test]
    fn sharpen_overshoots_edge() {
        let mut g = TileGrid::new(16, 16).unwrap();
        for x in 0..16 {
            g.fill_rect(
                x,
                0,
                1,
                16,
                if x < 8 {
                    [50, 50, 50, 255]
                } else {
                    [200, 200, 200, 255]
                },
            );
        }
        apply_filter(
            &mut g,
            0,
            0,
            16,
            16,
            FilterOptions {
                kind: FilterKind::Sharpen,
                amount: 100.0,
            },
            None,
        );
        assert_eq!(px(&g, 7, 8)[0], 0);
        assert_eq!(px(&g, 8, 8)[0], 255);
        assert_eq!(px(&g, 2, 8)[0], 50);
        assert_eq!(px(&g, 6, 8)[0], 50);
    }

    #[test]
    fn noise_is_bounded_and_skips_transparent() {
        let mut g = solid(64, 64, [100, 100, 100, 255]);
        apply_filter(
            &mut g,
            0,
            0,
            64,
            64,
            FilterOptions {
                kind: FilterKind::Noise,
                amount: 30.0,
            },
            None,
        );
        let res = read_all(&g, 64, 64);
        let (mut min, mut max) = (255u8, 0u8);
        for c in res.chunks_exact(4) {
            min = min.min(c[0]);
            max = max.max(c[0]);
            assert_eq!(c[3], 255);
        }
        assert!(min >= 70 && max <= 130);
        assert!(min < 100 && max > 100);
        let mut g2 = TileGrid::new(64, 64).unwrap();
        g2.fill_rect(10, 10, 5, 5, [200, 200, 200, 255]);
        apply_filter(
            &mut g2,
            0,
            0,
            64,
            64,
            FilterOptions {
                kind: FilterKind::Noise,
                amount: 30.0,
            },
            None,
        );
        assert_eq!(px(&g2, 40, 40), [0, 0, 0, 0]);
    }

    #[test]
    fn pixelate_block_average() {
        let mut g = TileGrid::new(8, 8).unwrap();
        for y in 0..8 {
            for x in 0..8 {
                let v = if x < 4 {
                    if (x + y) % 2 == 0 {
                        0
                    } else {
                        255
                    }
                } else {
                    200
                };
                g.fill_rect(x, y, 1, 1, [v, v, v, 255]);
            }
        }
        apply_filter(
            &mut g,
            0,
            0,
            8,
            8,
            FilterOptions {
                kind: FilterKind::Pixelate,
                amount: 4.0,
            },
            None,
        );
        assert_eq!(px(&g, 0, 0), [128, 128, 128, 255]);
        assert_eq!(px(&g, 3, 3), [128, 128, 128, 255]);
        assert_eq!(px(&g, 4, 0), [200, 200, 200, 255]);
        assert_eq!(px(&g, 7, 7), [200, 200, 200, 255]);
    }

    #[test]
    fn blur_respects_rect() {
        let mut g = solid(32, 32, [0, 0, 0, 255]);
        g.fill_rect(16, 16, 1, 1, [255, 255, 255, 255]);
        apply_filter(
            &mut g,
            8,
            8,
            16,
            16,
            FilterOptions {
                kind: FilterKind::Blur,
                amount: 2.0,
            },
            None,
        );
        assert!(px(&g, 16, 16)[0] < 255);
        assert_eq!(px(&g, 2, 2), [0, 0, 0, 255]);
    }

    #[test]
    fn unsharp_overshoots_and_leaves_far_alone() {
        let mut g = TileGrid::new(64, 64).unwrap();
        g.fill_rect(0, 0, 64, 64, [50, 50, 50, 255]);
        g.fill_rect(32, 0, 32, 64, [200, 200, 200, 255]);
        apply_filter(
            &mut g,
            8,
            8,
            48,
            48,
            FilterOptions {
                kind: FilterKind::Unsharp,
                amount: 50.0,
            },
            None,
        );
        assert_eq!(px(&g, 12, 32)[0], 50);
        assert_eq!(px(&g, 52, 32)[0], 200);
        assert!(px(&g, 31, 32)[0] < 50);
        assert!(px(&g, 33, 32)[0] > 200);
        assert_eq!(px(&g, 12, 32)[3], 255);
        assert_eq!(px(&g, 33, 32)[3], 255);
    }

    #[test]
    fn sharpen_keeps_alpha() {
        let mut g = TileGrid::new(16, 16).unwrap();
        g.fill_rect(4, 4, 8, 8, [255, 0, 0, 100]);
        apply_filter(
            &mut g,
            0,
            0,
            16,
            16,
            FilterOptions {
                kind: FilterKind::Sharpen,
                amount: 60.0,
            },
            None,
        );
        for c in read_all(&g, 16, 16).chunks_exact(4) {
            assert!(c[3] == 0 || c[3] == 100);
        }
    }

    #[test]
    fn pixelate_keeps_red_premultiplied() {
        let mut g = TileGrid::new(16, 16).unwrap();
        g.fill_rect(0, 0, 8, 16, [255, 0, 0, 255]);
        apply_filter(
            &mut g,
            0,
            0,
            16,
            16,
            FilterOptions {
                kind: FilterKind::Pixelate,
                amount: 16.0,
            },
            None,
        );
        let res = read_all(&g, 16, 16);
        let a = res[3];
        assert!(a > 110 && a < 146);
        assert!(res[(16 + 1) * 4] > 250);
    }
}
