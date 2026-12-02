//! Selection morphology: port of `src/engine/selectops.ts`.
//!
//! Every operation returns a NEW `SelectionMask`, so the caller can push an
//! undoable command without aliasing the live selection.

use crate::jsmath::js_round;
use crate::mask::{PixelMask, Rect, SelectionMask};

fn walk_rect(m: &SelectionMask, pad: i64) -> Rect {
    let Some(b) = m.bbox() else {
        return Rect {
            x: 0,
            y: 0,
            w: 0,
            h: 0,
        };
    };
    let x = (b.x - pad).max(0);
    let y = (b.y - pad).max(0);
    let x1 = (b.x + b.w + pad).min(m.width());
    let y1 = (b.y + b.h + pad).min(m.height());
    Rect {
        x,
        y,
        w: x1 - x,
        h: y1 - y,
    }
}

fn clone_mask(m: &SelectionMask) -> SelectionMask {
    let mut out = SelectionMask::new(m.width(), m.height());
    let r = walk_rect(m, 0);
    for y in r.y..r.y + r.h {
        for x in r.x..r.x + r.w {
            let v = m.alpha_at(x, y);
            if v > 0 {
                out.set_alpha(x, y, v);
            }
        }
    }
    out
}

fn disc(radius: i64) -> Vec<(i64, i64)> {
    let mut out = Vec::new();
    let r2 = radius * radius;
    for dy in -radius..=radius {
        for dx in -radius..=radius {
            if dx * dx + dy * dy <= r2 {
                out.push((dx, dy));
            }
        }
    }
    out
}

pub fn expand_selection(m: &SelectionMask, radius: f64) -> SelectionMask {
    let r = js_round(radius).max(0.0) as i64;
    if r == 0 {
        return clone_mask(m);
    }
    let rect = walk_rect(m, r);
    let mut out = SelectionMask::new(m.width(), m.height());
    if rect.w == 0 || rect.h == 0 {
        return out;
    }
    let kern = disc(r);
    for y in rect.y..rect.y + rect.h {
        for x in rect.x..rect.x + rect.w {
            let mut best = 0u8;
            for &(dx, dy) in &kern {
                let v = m.alpha_at(x + dx, y + dy);
                if v > best {
                    best = v;
                    if best == 255 {
                        break;
                    }
                }
            }
            if best > 0 {
                out.set_alpha(x, y, best);
            }
        }
    }
    out
}

pub fn contract_selection(m: &SelectionMask, radius: f64) -> SelectionMask {
    let r = js_round(radius).max(0.0) as i64;
    if r == 0 {
        return clone_mask(m);
    }
    let rect = walk_rect(m, 0);
    let mut out = SelectionMask::new(m.width(), m.height());
    if rect.w == 0 || rect.h == 0 {
        return out;
    }
    let kern = disc(r);
    for y in rect.y..rect.y + rect.h {
        for x in rect.x..rect.x + rect.w {
            let mut worst = 255u8;
            for &(dx, dy) in &kern {
                let nx = x + dx;
                let ny = y + dy;
                let v = if nx < 0 || ny < 0 || nx >= m.width() || ny >= m.height() {
                    0
                } else {
                    m.alpha_at(nx, ny)
                };
                if v < worst {
                    worst = v;
                    if worst == 0 {
                        break;
                    }
                }
            }
            if worst > 0 {
                out.set_alpha(x, y, worst);
            }
        }
    }
    out
}

pub fn feather_selection(m: &SelectionMask, radius: f64) -> SelectionMask {
    let r = js_round(radius).max(1.0) as i64;
    let rect = walk_rect(m, r * 2);
    let mut out = SelectionMask::new(m.width(), m.height());
    if rect.w == 0 || rect.h == 0 {
        return out;
    }
    let w = rect.w as usize;
    let h = rect.h as usize;
    let mut src = vec![0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            src[y * w + x] = m.alpha_at(rect.x + x as i64, rect.y + y as i64) as f32 / 255.0;
        }
    }
    let mut buf = src;
    for _pass in 0..2 {
        let mut tmp = vec![0f32; w * h];
        for y in 0..h {
            for x in 0..w {
                let mut sum = 0f32;
                let mut n = 0i64;
                for k in -r..=r {
                    let sx = x as i64 + k;
                    if sx < 0 || sx >= w as i64 {
                        continue;
                    }
                    sum += buf[y * w + sx as usize];
                    n += 1;
                }
                tmp[y * w + x] = sum / n as f32;
            }
        }
        let mut out2 = vec![0f32; w * h];
        for y in 0..h {
            for x in 0..w {
                let mut sum = 0f32;
                let mut n = 0i64;
                for k in -r..=r {
                    let sy = y as i64 + k;
                    if sy < 0 || sy >= h as i64 {
                        continue;
                    }
                    sum += tmp[sy as usize * w + x];
                    n += 1;
                }
                out2[y * w + x] = sum / n as f32;
            }
        }
        buf = out2;
    }
    for y in 0..h {
        for x in 0..w {
            let v = js_round(buf[y * w + x] as f64 * 255.0) as u8;
            if v > 0 {
                out.set_alpha(rect.x + x as i64, rect.y + y as i64, v);
            }
        }
    }
    out
}

pub fn smooth_selection(m: &SelectionMask, radius: f64) -> SelectionMask {
    let r = js_round(radius).max(1.0);
    contract_selection(&expand_selection(m, r), r)
}

fn average_selected(
    m: &SelectionMask,
    pixels: &[u8],
    width: usize,
    height: usize,
) -> Option<(f64, f64, f64)> {
    let mut ar = 0f64;
    let mut ag = 0f64;
    let mut ab = 0f64;
    let mut n = 0u64;
    for y in 0..height {
        for x in 0..width {
            if m.alpha_at(x as i64, y as i64) < 128 {
                continue;
            }
            let i = (y * width + x) * 4;
            if i + 2 >= pixels.len() {
                continue;
            }
            ar += pixels[i] as f64;
            ag += pixels[i + 1] as f64;
            ab += pixels[i + 2] as f64;
            n += 1;
        }
    }
    if n == 0 {
        None
    } else {
        Some((ar / n as f64, ag / n as f64, ab / n as f64))
    }
}

pub fn grow_selection(
    m: &SelectionMask,
    pixels: &[u8],
    width: usize,
    height: usize,
    tolerance: f64,
) -> SelectionMask {
    let mut out = clone_mask(m);
    let Some((ar, ag, ab)) = average_selected(m, pixels, width, height) else {
        return out;
    };
    let tol = tolerance.max(0.0);
    let rect = walk_rect(m, 1);
    for y in rect.y..rect.y + rect.h {
        for x in rect.x..rect.x + rect.w {
            if m.alpha_at(x, y) > 0 {
                continue;
            }
            let touching = [(1, 0), (-1, 0), (0, 1), (0, -1)]
                .iter()
                .any(|&(dx, dy)| m.alpha_at(x + dx, y + dy) > 0);
            if !touching {
                continue;
            }
            let nx = x.clamp(0, width as i64 - 1);
            let ny = y.clamp(0, height as i64 - 1);
            let i = (ny as usize * width + nx as usize) * 4;
            if i + 2 >= pixels.len() {
                continue;
            }
            if (pixels[i] as f64 - ar).abs() <= tol
                && (pixels[i + 1] as f64 - ag).abs() <= tol
                && (pixels[i + 2] as f64 - ab).abs() <= tol
            {
                out.set_alpha(x, y, 255);
            }
        }
    }
    out
}

pub fn similar_selection(
    m: &SelectionMask,
    pixels: &[u8],
    width: usize,
    height: usize,
    tolerance: f64,
) -> SelectionMask {
    let Some((ar, ag, ab)) = average_selected(m, pixels, width, height) else {
        return clone_mask(m);
    };
    let mut out = SelectionMask::new(width as i64, height as i64);
    let tol = tolerance.max(0.0);
    for y in 0..height {
        for x in 0..width {
            let i = (y * width + x) * 4;
            if i + 2 >= pixels.len() {
                continue;
            }
            if (pixels[i] as f64 - ar).abs() <= tol
                && (pixels[i + 1] as f64 - ag).abs() <= tol
                && (pixels[i + 2] as f64 - ab).abs() <= tol
            {
                out.set_alpha(x as i64, y as i64, 255);
            }
        }
    }
    out
}

pub fn border_selection(m: &SelectionMask, width: f64) -> SelectionMask {
    let r = js_round(width).max(1.0);
    let shrunk = contract_selection(m, r);
    let mut out = SelectionMask::new(m.width(), m.height());
    let rect = walk_rect(m, 0);
    for y in rect.y..rect.y + rect.h {
        for x in rect.x..rect.x + rect.w {
            let outer = m.alpha_at(x, y);
            let inner = shrunk.alpha_at(x, y);
            if outer > inner {
                out.set_alpha(x, y, outer);
            }
        }
    }
    out
}

pub fn colour_range_selection(
    pixels: &[u8],
    width: usize,
    height: usize,
    colour: [u8; 3],
    fuzziness: f64,
) -> SelectionMask {
    let mut out = SelectionMask::new(width as i64, height as i64);
    let tol = js_round((fuzziness / 200.0) * 255.0).max(1.0) as i32;
    for y in 0..height {
        for x in 0..width {
            let i = (y * width + x) * 4;
            if i + 3 >= pixels.len() || pixels[i + 3] == 0 {
                continue;
            }
            let d = (pixels[i] as i32 - colour[0] as i32)
                .abs()
                .max((pixels[i + 1] as i32 - colour[1] as i32).abs())
                .max((pixels[i + 2] as i32 - colour[2] as i32).abs());
            if d <= tol {
                out.set_alpha(x as i64, y as i64, 255);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(m: &SelectionMask) -> usize {
        let mut n = 0;
        for y in 0..m.height() {
            for x in 0..m.width() {
                if m.alpha_at(x, y) == 255 {
                    n += 1;
                }
            }
        }
        n
    }

    fn boxed(w: i64, h: i64, x: i64, y: i64, bw: i64, bh: i64) -> SelectionMask {
        let mut m = SelectionMask::new(w, h);
        m.select_rect(x as f64, y as f64, bw as f64, bh as f64);
        m
    }

    #[test]
    fn expand_grows_outward() {
        let m = boxed(40, 40, 15, 15, 10, 10);
        assert_eq!(area(&m), 100);
        let e = expand_selection(&m, 2.0);
        assert!(area(&e) > 100);
        assert_eq!(e.alpha_at(20, 20), 255);
        assert_eq!(m.alpha_at(13, 20), 0);
        assert_eq!(e.alpha_at(13, 20), 255);
    }

    #[test]
    fn contract_shrinks_and_erases() {
        let m = boxed(40, 40, 15, 15, 10, 10);
        let c = contract_selection(&m, 2.0);
        assert!(area(&c) < 100);
        assert_eq!(m.alpha_at(15, 20), 255);
        assert_eq!(c.alpha_at(15, 20), 0);
        let tiny = boxed(20, 20, 9, 9, 2, 2);
        assert_eq!(area(&contract_selection(&tiny, 3.0)), 0);
    }

    #[test]
    fn expand_then_contract_is_near_identity() {
        let m = boxed(40, 40, 12, 12, 16, 16);
        let round = contract_selection(&expand_selection(&m, 2.0), 2.0);
        assert!((area(&round) as i64 - area(&m) as i64).abs() <= 16);
    }

    #[test]
    fn feather_softens_without_losing_core() {
        let m = boxed(40, 40, 10, 10, 20, 20);
        let f = feather_selection(&m, 4.0);
        assert_eq!(f.alpha_at(20, 20), 255);
        let edge = f.alpha_at(10, 20);
        assert!(edge > 0 && edge < 255, "edge={edge}");
        assert_eq!(f.alpha_at(0, 0), 0);
    }

    #[test]
    fn smooth_keeps_a_speck_region() {
        let m = boxed(30, 30, 14, 14, 3, 1);
        let s = smooth_selection(&m, 1.0);
        assert!(area(&s) > 0);
    }

    #[test]
    fn grow_only_matches_neighbour_colour() {
        let (w, h) = (20usize, 20usize);
        let mut px = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                let blue = y >= 10;
                px[i] = if blue { 0 } else { 200 };
                px[i + 1] = if blue { 0 } else { 200 };
                px[i + 2] = if blue { 255 } else { 200 };
                px[i + 3] = 255;
            }
        }
        let mut m = SelectionMask::new(w as i64, h as i64);
        m.select_rect(8.0, 8.0, 4.0, 2.0);
        let g = grow_selection(&m, &px, w, h, 20.0);
        assert_eq!(g.alpha_at(8, 9), 255);
        assert_eq!(g.alpha_at(8, 11), 0);
        assert!(area(&g) >= area(&m));
    }

    #[test]
    fn similar_finds_far_twin() {
        let (w, h) = (20usize, 20usize);
        let mut px = vec![0u8; w * h * 4];
        for i in (0..px.len()).step_by(4) {
            px[i] = 10;
            px[i + 1] = 10;
            px[i + 2] = 10;
            px[i + 3] = 255;
        }
        for &(x, y) in &[(2usize, 2usize), (15, 15)] {
            let i = (y * w + x) * 4;
            px[i] = 240;
            px[i + 1] = 20;
            px[i + 2] = 20;
        }
        let mut m = SelectionMask::new(w as i64, h as i64);
        m.set_alpha(2, 2, 255);
        let s = similar_selection(&m, &px, w, h, 10.0);
        assert_eq!(s.alpha_at(2, 2), 255);
        assert_eq!(s.alpha_at(15, 15), 255);
        assert_eq!(s.alpha_at(8, 8), 0);
    }

    #[test]
    fn border_hollows_the_centre() {
        let m = boxed(40, 40, 10, 10, 20, 20);
        let b = border_selection(&m, 3.0);
        assert_eq!(b.alpha_at(20, 20), 0);
        assert_eq!(b.alpha_at(10, 20), 255);
        assert!(area(&b) < area(&m));
    }

    #[test]
    fn empty_selection_survives_every_op() {
        let m = SelectionMask::new(10, 10);
        assert_eq!(area(&expand_selection(&m, 3.0)), 0);
        assert_eq!(area(&contract_selection(&m, 3.0)), 0);
        assert_eq!(area(&feather_selection(&m, 3.0)), 0);
        assert_eq!(area(&border_selection(&m, 2.0)), 0);
    }

    #[test]
    fn colour_range_respects_fuzziness() {
        let (w, h) = (8usize, 4usize);
        let mut px = vec![0u8; w * h * 4];
        let mut put = |x: usize, y: usize, c: [u8; 3]| {
            let i = (y * w + x) * 4;
            px[i] = c[0];
            px[i + 1] = c[1];
            px[i + 2] = c[2];
            px[i + 3] = 255;
        };
        for y in 0..h {
            for x in 0..w {
                put(x, y, [200, 100, 50]);
            }
        }
        put(0, 0, [205, 104, 46]);
        put(7, 3, [10, 200, 10]);
        let near = colour_range_selection(&px, w, h, [200, 100, 50], 40.0);
        assert_eq!(near.alpha_at(3, 2), 255);
        assert_eq!(near.alpha_at(0, 0), 255);
        assert_eq!(near.alpha_at(7, 3), 0);
        let tight = colour_range_selection(&px, w, h, [200, 100, 50], 1.0);
        assert_eq!(tight.alpha_at(0, 0), 0);
    }
}
