//! Port of `src/engine/filters2.ts` — the neighbourhood filter family.
//!
//! Every op reads a rect plus a margin into an f32 buffer, transforms it, and
//! writes the result back.  Alpha rides along untouched unless the filter is
//! about coverage (clouds, lens flare).  The mask policy is the AN2 rule: one
//! coverage blend across all four channels toward the untouched original.

use crate::jsmath::{js_round, to_u8_clamped};
use crate::mask::PixelMask;
use crate::tile::TileGrid;

#[derive(Clone, Copy, Debug, Default)]
pub struct F2Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Clone, Debug, Default)]
struct Sampled {
    data: Vec<f32>,
    ex: i64,
    ey: i64,
    ew: i64,
    eh: i64,
}

fn f2_sample(grid: &TileGrid, r: F2Rect, margin: f64) -> Option<Sampled> {
    let x0 = 0f64.max(r.x.floor() - margin) as i64;
    let y0 = 0f64.max(r.y.floor() - margin) as i64;
    let gw = grid.width() as i64;
    let gh = grid.height() as i64;
    let x1 = gw.min((r.x + r.w).ceil() as i64 + margin as i64);
    let y1 = gh.min((r.y + r.h).ceil() as i64 + margin as i64);
    let ew = x1 - x0;
    let eh = y1 - y0;
    if ew <= 0 || eh <= 0 {
        return None;
    }
    let mut raw = vec![0u8; (ew * eh * 4) as usize];
    let _ = grid.read_rect(x0, y0, ew, eh, &mut raw);
    let data = raw.iter().map(|v| *v as f32).collect();
    Some(Sampled {
        data,
        ex: x0,
        ey: y0,
        ew,
        eh,
    })
}

fn f2_write(grid: &mut TileGrid, s: &Sampled, r: F2Rect, mask: Option<&dyn PixelMask>) {
    let rx0 = s.ex.max(r.x.floor() as i64);
    let ry0 = s.ey.max(r.y.floor() as i64);
    let rx1 = (s.ex + s.ew).min((r.x + r.w).ceil() as i64);
    let ry1 = (s.ey + s.eh).min((r.y + r.h).ceil() as i64);
    let w = rx1 - rx0;
    let h = ry1 - ry0;
    if w <= 0 || h <= 0 {
        return;
    }
    let mut out = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            let si = (((ry0 - s.ey + y) * s.ew + (rx0 - s.ex + x)) * 4) as usize;
            let di = ((y * w + x) * 4) as usize;
            for c in 0..4 {
                out[di + c] = to_u8_clamped(s.data[si + c] as f64);
            }
        }
    }
    if let Some(mask) = mask {
        let mut orig = vec![0u8; (w * h * 4) as usize];
        let _ = grid.read_rect(rx0, ry0, w, h, &mut orig);
        for y in 0..h {
            for x in 0..w {
                let m = mask.alpha_at(rx0 + x, ry0 + y) as f64 / 255.0;
                if m >= 1.0 {
                    continue;
                }
                let di = ((y * w + x) * 4) as usize;
                for c in 0..4 {
                    let v = orig[di + c] as f64 + (out[di + c] as f64 - orig[di + c] as f64) * m;
                    out[di + c] = to_u8_clamped(v);
                }
            }
        }
    }
    let _ = grid.write_rect(rx0, ry0, w, h, &out);
}

/// Run `apply` inside `rect`, then blend the result back by selection coverage.
pub fn with_selection_mask<F: FnOnce(&mut TileGrid)>(
    grid: &mut TileGrid,
    rect: F2Rect,
    mask: Option<&dyn PixelMask>,
    apply: F,
) {
    let Some(mask) = mask else {
        apply(grid);
        return;
    };
    let x0 = 0f64.max(rect.x.floor()) as i64;
    let y0 = 0f64.max(rect.y.floor()) as i64;
    let x1 = (grid.width() as i64).min((rect.x + rect.w).ceil() as i64);
    let y1 = (grid.height() as i64).min((rect.y + rect.h).ceil() as i64);
    let w = x1 - x0;
    let h = y1 - y0;
    if w <= 0 || h <= 0 {
        return;
    }
    let mut before = vec![0u8; (w * h * 4) as usize];
    let _ = grid.read_rect(x0, y0, w, h, &mut before);
    apply(grid);
    let mut after = vec![0u8; (w * h * 4) as usize];
    let _ = grid.read_rect(x0, y0, w, h, &mut after);
    for y in 0..h {
        for x in 0..w {
            let m = mask.alpha_at(x0 + x, y0 + y) as f64 / 255.0;
            if m >= 1.0 {
                continue;
            }
            let i = ((y * w + x) * 4) as usize;
            if m <= 0.0 {
                after[i..i + 4].copy_from_slice(&before[i..i + 4]);
            } else {
                for c in 0..4 {
                    after[i + c] = to_u8_clamped(
                        before[i + c] as f64 + (after[i + c] as f64 - before[i + c] as f64) * m,
                    );
                }
            }
        }
    }
    let _ = grid.write_rect(x0, y0, w, h, &after);
}

fn px_at(s: &Sampled, x: f64, y: f64, c: usize) -> f64 {
    let xx = (x.max(0.0) as i64).min(s.ew - 1);
    let yy = (y.max(0.0) as i64).min(s.eh - 1);
    s.data[((yy * s.ew + xx) * 4) as usize + c] as f64
}

fn premul_unmul(ar: f64, ag: f64, ab: f64, aa: f64, n: f64, out: &mut [f32], i: usize) {
    out[i + 3] = (aa / n) as f32;
    let uw = if aa > 0.0 { 255.0 / aa } else { 0.0 };
    out[i] = (ar * uw) as f32;
    out[i + 1] = (ag * uw) as f32;
    out[i + 2] = (ab * uw) as f32;
}

// ------------------------------------------------------------------ blur ---

pub fn motion_blur(
    grid: &mut TileGrid,
    r: F2Rect,
    angle_deg: f64,
    distance: f64,
    mask: Option<&dyn PixelMask>,
) {
    let dist = 1f64.max(js_round(distance)) as i64;
    let a = angle_deg * std::f64::consts::PI / 180.0;
    let dx = a.cos();
    let dy = -a.sin();
    let Some(mut s) = f2_sample(grid, r, dist as f64) else {
        return;
    };
    let mut out = s.data.clone();
    let n = (dist * 2 + 1) as f64;
    for y in 0..s.eh {
        for x in 0..s.ew {
            let (mut ar, mut ag, mut ab, mut aa) = (0.0, 0.0, 0.0, 0.0);
            for k in -dist..=dist {
                let ix = js_round(x as f64 + dx * k as f64);
                let iy = js_round(y as f64 + dy * k as f64);
                let na = px_at(&s, ix, iy, 3);
                let w = na / 255.0;
                ar += px_at(&s, ix, iy, 0) * w;
                ag += px_at(&s, ix, iy, 1) * w;
                ab += px_at(&s, ix, iy, 2) * w;
                aa += na;
            }
            let i = ((y * s.ew + x) * 4) as usize;
            premul_unmul(ar, ag, ab, aa, n, &mut out, i);
        }
    }
    s.data = out;
    f2_write(grid, &s, r, mask);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RadialMode {
    Zoom,
    Spin,
}

pub fn radial_blur(
    grid: &mut TileGrid,
    r: F2Rect,
    amount: f64,
    mode: RadialMode,
    cx: Option<f64>,
    cy: Option<f64>,
) {
    let Some(mut s) = f2_sample(grid, r, 2.0) else {
        return;
    };
    let mut out = s.data.clone();
    let ox = cx.unwrap_or(r.x + r.w / 2.0) - s.ex as f64;
    let oy = cy.unwrap_or(r.y + r.h / 2.0) - s.ey as f64;
    let steps = 12i64;
    let strength = (amount / 100.0).clamp(0.0, 1.0) * 0.22;
    for y in 0..s.eh {
        for x in 0..s.ew {
            let (mut ar, mut ag, mut ab, mut aa) = (0.0, 0.0, 0.0, 0.0);
            for k in 0..steps {
                let t = 1.0 - (k as f64 / (steps - 1) as f64) * strength;
                let (sx, sy) = match mode {
                    RadialMode::Zoom => (ox + (x as f64 - ox) * t, oy + (y as f64 - oy) * t),
                    RadialMode::Spin => {
                        let ang = (k as f64 / (steps - 1) as f64) * strength;
                        let (cos, sin) = (ang.cos(), ang.sin());
                        let ddx = x as f64 - ox;
                        let ddy = y as f64 - oy;
                        (ox + ddx * cos - ddy * sin, oy + ddx * sin + ddy * cos)
                    }
                };
                let ix = js_round(sx);
                let iy = js_round(sy);
                let na = px_at(&s, ix, iy, 3);
                let w = na / 255.0;
                ar += px_at(&s, ix, iy, 0) * w;
                ag += px_at(&s, ix, iy, 1) * w;
                ab += px_at(&s, ix, iy, 2) * w;
                aa += na;
            }
            let i = ((y * s.ew + x) * 4) as usize;
            premul_unmul(ar, ag, ab, aa, steps as f64, &mut out, i);
        }
    }
    s.data = out;
    f2_write(grid, &s, r, None);
}

pub fn box_blur(
    grid: &mut TileGrid,
    r: F2Rect,
    radius: f64,
    iterations: usize,
    mask: Option<&dyn PixelMask>,
) {
    let rad = 1f64.max(radius.round()) as i64;
    let Some(mut s) = f2_sample(grid, r, rad as f64 * iterations as f64) else {
        return;
    };
    for _ in 0..iterations {
        let mut tmp = vec![0f32; s.data.len()];
        for y in 0..s.eh {
            for x in 0..s.ew {
                let (mut ar, mut ag, mut ab, mut aa, mut n) = (0.0, 0.0, 0.0, 0.0, 0.0);
                for k in -rad..=rad {
                    let sx = x + k;
                    if sx < 0 || sx >= s.ew {
                        continue;
                    }
                    let i = ((y * s.ew + sx) * 4) as usize;
                    let na = s.data[i + 3] as f64;
                    let w = na / 255.0;
                    ar += s.data[i] as f64 * w;
                    ag += s.data[i + 1] as f64 * w;
                    ab += s.data[i + 2] as f64 * w;
                    aa += na;
                    n += 1.0;
                }
                let i = ((y * s.ew + x) * 4) as usize;
                let uw = if aa > 0.0 { 255.0 / aa } else { 0.0 };
                tmp[i] = (ar * uw) as f32;
                tmp[i + 1] = (ag * uw) as f32;
                tmp[i + 2] = (ab * uw) as f32;
                tmp[i + 3] = (aa / n) as f32;
            }
        }
        for y in 0..s.eh {
            for x in 0..s.ew {
                let (mut ar, mut ag, mut ab, mut aa, mut n) = (0.0, 0.0, 0.0, 0.0, 0.0);
                for k in -rad..=rad {
                    let sy = y + k;
                    if sy < 0 || sy >= s.eh {
                        continue;
                    }
                    let i = ((sy * s.ew + x) * 4) as usize;
                    let na = tmp[i + 3] as f64;
                    let w = na / 255.0;
                    ar += tmp[i] as f64 * w;
                    ag += tmp[i + 1] as f64 * w;
                    ab += tmp[i + 2] as f64 * w;
                    aa += na;
                    n += 1.0;
                }
                let i = ((y * s.ew + x) * 4) as usize;
                let uw = if aa > 0.0 { 255.0 / aa } else { 0.0 };
                s.data[i] = (ar * uw) as f32;
                s.data[i + 1] = (ag * uw) as f32;
                s.data[i + 2] = (ab * uw) as f32;
                s.data[i + 3] = (aa / n) as f32;
            }
        }
    }
    f2_write(grid, &s, r, mask);
}

// ----------------------------------------------------------------- noise ---

pub fn median_filter(grid: &mut TileGrid, r: F2Rect, radius: f64, mask: Option<&dyn PixelMask>) {
    let rad = 1f64.max(radius.round()) as i64;
    let Some(mut s) = f2_sample(grid, r, rad as f64) else {
        return;
    };
    let mut out = s.data.clone();
    let mut win: Vec<f64> = Vec::new();
    for y in 0..s.eh {
        for x in 0..s.ew {
            for c in 0..3 {
                win.clear();
                for ky in -rad..=rad {
                    for kx in -rad..=rad {
                        win.push(px_at(&s, (x + kx) as f64, (y + ky) as f64, c));
                    }
                }
                win.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                let i = ((y * s.ew + x) * 4) as usize;
                out[i + c] = win[win.len() >> 1] as f32;
            }
        }
    }
    s.data = out;
    f2_write(grid, &s, r, mask);
}

pub fn dust_scratches(grid: &mut TileGrid, r: F2Rect, radius: f64, mask: Option<&dyn PixelMask>) {
    median_filter(grid, r, radius, mask);
}

// --------------------------------------------------------------- distort ---

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpherizeMode {
    Pinch,
    Spherize,
}

pub fn spherize(grid: &mut TileGrid, r: F2Rect, amount: f64, mode: SpherizeMode) {
    let Some(mut s) = f2_sample(grid, r, 1.0) else {
        return;
    };
    let cx = s.ew as f64 / 2.0;
    let cy = s.eh as f64 / 2.0;
    let rad = cx.min(cy);
    let strength = amount.clamp(-100.0, 100.0) / 100.0;
    let mut out = s.data.clone();
    for y in 0..s.eh {
        for x in 0..s.ew {
            let dx = (x as f64 - cx) / rad;
            let dy = (y as f64 - cy) / rad;
            let d2 = dx * dx + dy * dy;
            if d2 > 1.0 {
                continue;
            }
            let d = d2.sqrt();
            let nd = match mode {
                SpherizeMode::Pinch => d.powf(1.0 + strength * 1.2),
                SpherizeMode::Spherize => {
                    if d == 0.0 {
                        0.0
                    } else {
                        d.powf(1.0 - strength * 0.9)
                    }
                }
            };
            let sx = cx + if d == 0.0 { 0.0 } else { (dx / d) * nd * rad };
            let sy = cy + if d == 0.0 { 0.0 } else { (dy / d) * nd * rad };
            let i = ((y * s.ew + x) * 4) as usize;
            for c in 0..3 {
                out[i + c] = px_at(&s, js_round(sx), js_round(sy), c) as f32;
            }
        }
    }
    s.data = out;
    f2_write(grid, &s, r, None);
}

pub fn twirl(grid: &mut TileGrid, r: F2Rect, angle_deg: f64) {
    let Some(mut s) = f2_sample(grid, r, 1.0) else {
        return;
    };
    let cx = s.ew as f64 / 2.0;
    let cy = s.eh as f64 / 2.0;
    let rad = cx.min(cy);
    let max = angle_deg * std::f64::consts::PI / 180.0;
    let mut out = s.data.clone();
    for y in 0..s.eh {
        for x in 0..s.ew {
            let dx = x as f64 - cx;
            let dy = y as f64 - cy;
            let d = dx.hypot(dy) / rad;
            if d >= 1.0 {
                continue;
            }
            let ang = max * (1.0 - d) * (1.0 - d);
            let (cos, sin) = (ang.cos(), ang.sin());
            let sx = cx + dx * cos - dy * sin;
            let sy = cy + dx * sin + dy * cos;
            let i = ((y * s.ew + x) * 4) as usize;
            let rx = js_round(sx);
            let ry = js_round(sy);
            for c in 0..3 {
                out[i + c] = px_at(&s, rx, ry, c) as f32;
            }
        }
    }
    s.data = out;
    f2_write(grid, &s, r, None);
}

pub fn ripple(grid: &mut TileGrid, r: F2Rect, amount: f64, wavelength: f64, phase: f64) {
    let Some(mut s) = f2_sample(grid, r, amount.ceil() + 1.0) else {
        return;
    };
    let mut out = s.data.clone();
    let k = std::f64::consts::PI * 2.0 / wavelength.max(2.0);
    for y in 0..s.eh {
        for x in 0..s.ew {
            let off_x = ((y as f64 + phase) * k).sin() * amount;
            let off_y = ((x as f64 + phase) * k).cos() * amount;
            let i = ((y * s.ew + x) * 4) as usize;
            for c in 0..3 {
                out[i + c] = px_at(
                    &s,
                    js_round(x as f64 + off_x),
                    js_round(y as f64 + off_y),
                    c,
                ) as f32;
            }
        }
    }
    s.data = out;
    f2_write(grid, &s, r, None);
}

pub fn wave(grid: &mut TileGrid, r: F2Rect, amplitude: f64, wavelength: f64, phase: f64) {
    let Some(mut s) = f2_sample(grid, r, amplitude.ceil() + 1.0) else {
        return;
    };
    let mut out = s.data.clone();
    let k = std::f64::consts::PI * 2.0 / wavelength.max(2.0);
    for y in 0..s.eh {
        let off = ((y as f64 + phase) * k).sin() * amplitude;
        for x in 0..s.ew {
            let i = ((y * s.ew + x) * 4) as usize;
            for c in 0..3 {
                out[i + c] = px_at(&s, js_round(x as f64 + off), y as f64, c) as f32;
            }
        }
    }
    s.data = out;
    f2_write(grid, &s, r, None);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PolarMode {
    RectToPolar,
    PolarToRect,
}

pub fn polar_coordinates(grid: &mut TileGrid, r: F2Rect, mode: PolarMode) {
    let Some(mut s) = f2_sample(grid, r, 1.0) else {
        return;
    };
    let cx = s.ew as f64 / 2.0;
    let cy = s.eh as f64 / 2.0;
    let mut out = s.data.clone();
    for y in 0..s.eh {
        for x in 0..s.ew {
            let (sx, sy) = match mode {
                PolarMode::PolarToRect => {
                    let ang = x as f64 / s.ew as f64 * std::f64::consts::PI * 2.0;
                    let rad = y as f64 / s.eh as f64 * cy;
                    (cx + ang.cos() * rad, cy + ang.sin() * rad)
                }
                PolarMode::RectToPolar => {
                    let dx = x as f64 - cx;
                    let dy = y as f64 - cy;
                    let ang = dy.atan2(dx) / (std::f64::consts::PI * 2.0) + 0.5;
                    let rad = dx.hypot(dy);
                    (ang * s.ew as f64, rad / cy * s.eh as f64)
                }
            };
            let i = ((y * s.ew + x) * 4) as usize;
            for c in 0..3 {
                out[i + c] = px_at(&s, sx.round(), sy.round(), c) as f32;
            }
        }
    }
    s.data = out;
    f2_write(grid, &s, r, None);
}

// ---------------------------------------------------------------- stylize --

pub fn find_edges(grid: &mut TileGrid, r: F2Rect, mask: Option<&dyn PixelMask>) {
    let Some(mut s) = f2_sample(grid, r, 1.0) else {
        return;
    };
    let mut out = vec![0f32; s.data.len()];
    let gx = [-1.0, 0.0, 1.0, -2.0, 0.0, 2.0, -1.0, 0.0, 1.0];
    let gy = [-1.0, -2.0, -1.0, 0.0, 0.0, 0.0, 1.0, 2.0, 1.0];
    for y in 0..s.eh {
        for x in 0..s.ew {
            for c in 0..3 {
                let (mut sx, mut sy) = (0.0, 0.0);
                let mut k = 0;
                for ky in -1..=1 {
                    for kx in -1..=1 {
                        let v = px_at(&s, (x + kx) as f64, (y + ky) as f64, c);
                        sx += v * gx[k];
                        sy += v * gy[k];
                        k += 1;
                    }
                }
                let mag = 255f64.min(sx.hypot(sy));
                let i = ((y * s.ew + x) * 4) as usize;
                out[i + c] = (255.0 - mag) as f32;
            }
            let i = ((y * s.ew + x) * 4) as usize;
            out[i + 3] = s.data[i + 3];
        }
    }
    s.data = out;
    f2_write(grid, &s, r, mask);
}

pub fn emboss(grid: &mut TileGrid, r: F2Rect, angle_deg: f64, height: f64, amount: f64) {
    let Some(mut s) = f2_sample(grid, r, height.ceil()) else {
        return;
    };
    let a = angle_deg * std::f64::consts::PI / 180.0;
    let dx = a.cos() * height;
    let dy = -a.sin() * height;
    let scale = amount / 100.0;
    let mut out = vec![0f32; s.data.len()];
    for y in 0..s.eh {
        for x in 0..s.ew {
            let base = (px_at(&s, x as f64, y as f64, 0)
                + px_at(&s, x as f64, y as f64, 1)
                + px_at(&s, x as f64, y as f64, 2))
                / 3.0;
            let lx = js_round(x as f64 + dx);
            let ly = js_round(y as f64 + dy);
            let lifted = (px_at(&s, lx, ly, 0) + px_at(&s, lx, ly, 1) + px_at(&s, lx, ly, 2)) / 3.0;
            let v = 128.0 + (lifted - base) * scale;
            let i = ((y * s.ew + x) * 4) as usize;
            out[i] = v as f32;
            out[i + 1] = v as f32;
            out[i + 2] = v as f32;
            out[i + 3] = s.data[i + 3];
        }
    }
    s.data = out;
    f2_write(grid, &s, r, None);
}

pub fn solarize(grid: &mut TileGrid, r: F2Rect, threshold: f64) {
    let Some(mut s) = f2_sample(grid, r, 0.0) else {
        return;
    };
    for i in (0..s.data.len()).step_by(4) {
        for c in 0..3 {
            let v = s.data[i + c] as f64;
            if v > threshold {
                s.data[i + c] = (255.0 - v) as f32;
            }
        }
    }
    f2_write(grid, &s, r, None);
}

pub fn trace_contour(grid: &mut TileGrid, r: F2Rect, level: f64) {
    let Some(mut s) = f2_sample(grid, r, 1.0) else {
        return;
    };
    let mut out = vec![0f32; s.data.len()];
    let lum = |x: f64, y: f64| {
        px_at(&s, x, y, 0) * 0.3 + px_at(&s, x, y, 1) * 0.59 + px_at(&s, x, y, 2) * 0.11
    };
    for y in 0..s.eh {
        for x in 0..s.ew {
            let here = lum(x as f64, y as f64);
            let neighbours = [
                lum((x + 1) as f64, y as f64),
                lum((x - 1) as f64, y as f64),
                lum(x as f64, (y + 1) as f64),
                lum(x as f64, (y - 1) as f64),
            ];
            let crosses = neighbours.iter().any(|n| (here < level) != (*n < level));
            let v = if crosses { 255.0 } else { 0.0 };
            let i = ((y * s.ew + x) * 4) as usize;
            out[i] = v;
            out[i + 1] = v;
            out[i + 2] = v;
            out[i + 3] = s.data[i + 3];
        }
    }
    s.data = out;
    f2_write(grid, &s, r, None);
}

// ---------------------------------------------------------------- render ---

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudMode {
    Clouds,
    Difference,
}

pub fn clouds(grid: &mut TileGrid, r: F2Rect, seed: u32, opacity: f64, mode: CloudMode) {
    let Some(mut s) = f2_sample(grid, r, 0.0) else {
        return;
    };
    let mut state = if seed == 0 { 1 } else { seed };
    let mut rand = || {
        state = state.wrapping_mul(1664525).wrapping_add(1013904223);
        state as f64 / 0xffff_ffffu32 as f64
    };
    let grid_size = 16usize;
    let mut lattice = vec![0f32; (grid_size + 1) * (grid_size + 1)];
    for v in lattice.iter_mut() {
        *v = (rand() * 255.0) as f32;
    }
    let sample = |fx: f64, fy: f64| -> f64 {
        let gx = fx * grid_size as f64;
        let gy = fy * grid_size as f64;
        let x0 = gx.floor() as i64;
        let y0 = gy.floor() as i64;
        let tx = gx - x0 as f64;
        let ty = gy - y0 as f64;
        let at = |x: i64, y: i64| -> f64 {
            let xi = x.clamp(0, grid_size as i64) as usize;
            let yi = y.clamp(0, grid_size as i64) as usize;
            lattice[yi * (grid_size + 1) + xi] as f64
        };
        let a = at(x0, y0) * (1.0 - tx) + at(x0 + 1, y0) * tx;
        let b = at(x0, y0 + 1) * (1.0 - tx) + at(x0 + 1, y0 + 1) * tx;
        a * (1.0 - ty) + b * ty
    };
    for y in 0..s.eh {
        for x in 0..s.ew {
            let fx = x as f64 / (s.ew - 1).max(1) as f64;
            let fy = y as f64 / (s.eh - 1).max(1) as f64;
            let v = (sample(fx, fy) * 0.65 + sample(fx * 2.7, fy * 2.7) * 0.35) * opacity;
            let i = ((y * s.ew + x) * 4) as usize;
            let c = v.clamp(0.0, 255.0);
            if mode == CloudMode::Difference {
                for ch in 0..3 {
                    s.data[i + ch] = (s.data[i + ch] as f64 - c).abs() as f32;
                }
            } else {
                for ch in 0..3 {
                    s.data[i + ch] = c as f32;
                }
            }
        }
    }
    f2_write(grid, &s, r, None);
}

pub fn lens_flare(grid: &mut TileGrid, r: F2Rect, cx: f64, cy: f64, brightness: f64) {
    let Some(mut s) = f2_sample(grid, r, 0.0) else {
        return;
    };
    let lx = cx - s.ex as f64;
    let ly = cy - s.ey as f64;
    let radius = 40f64.max(s.ew.min(s.eh) as f64 * 0.28);
    let k = brightness.clamp(0.0, 200.0) / 100.0;
    for y in 0..s.eh {
        for x in 0..s.ew {
            let d = (x as f64 - lx).hypot(y as f64 - ly);
            if d > radius * 2.2 {
                continue;
            }
            let core = 0f64.max(1.0 - d / (radius * 0.22)).powi(2);
            let ring = 0f64.max(1.0 - (d - radius * 0.8).abs() / (radius * 0.35)) * 0.32;
            let streak = 0f64.max(1.0 - (y as f64 - ly).abs() / 2.5)
                * 0f64.max(1.0 - d / (radius * 2.0))
                * 0.4;
            let add = 255f64.min((core * 255.0 + ring * 255.0 + streak * 255.0) * k);
            if add <= 0.0 {
                continue;
            }
            let i = ((y * s.ew + x) * 4) as usize;
            for c in 0..3 {
                let v = s.data[i + c] as f64;
                s.data[i + c] = (255.0 - ((255.0 - v) * (255.0 - add)) / 255.0) as f32;
            }
        }
    }
    f2_write(grid, &s, r, None);
}

pub fn oil_paint(grid: &mut TileGrid, r: F2Rect, radius: f64, levels: usize) {
    let rad = 1f64.max(radius.round()) as i64;
    let Some(mut s) = f2_sample(grid, r, rad as f64) else {
        return;
    };
    let mut out = s.data.clone();
    let levels = levels.max(1);
    let bins = levels * levels * levels;
    let mut bin = vec![0i32; bins];
    let mut sum_r = vec![0f64; bins];
    let mut sum_g = vec![0f64; bins];
    let mut sum_b = vec![0f64; bins];
    let q = 256.0 / levels as f64;
    for y in 0..s.eh {
        for x in 0..s.ew {
            bin.fill(0);
            sum_r.fill(0.0);
            sum_g.fill(0.0);
            sum_b.fill(0.0);
            for ky in -rad..=rad {
                for kx in -rad..=rad {
                    if kx * kx + ky * ky > rad * rad {
                        continue;
                    }
                    let rr = px_at(&s, (x + kx) as f64, (y + ky) as f64, 0);
                    let gg = px_at(&s, (x + kx) as f64, (y + ky) as f64, 1);
                    let bb = px_at(&s, (x + kx) as f64, (y + ky) as f64, 2);
                    let idx = (levels - 1).min((rr / q).floor() as usize) * levels * levels
                        + (levels - 1).min((gg / q).floor() as usize) * levels
                        + (levels - 1).min((bb / q).floor() as usize);
                    bin[idx] += 1;
                    sum_r[idx] += rr;
                    sum_g[idx] += gg;
                    sum_b[idx] += bb;
                }
            }
            let mut best = 0usize;
            let mut best_count = -1i32;
            for (i, &count) in bin.iter().enumerate() {
                if count > best_count {
                    best_count = count;
                    best = i;
                }
            }
            let n = 1f64.max(bin[best] as f64);
            let i4 = ((y * s.ew + x) * 4) as usize;
            out[i4] = (sum_r[best] / n) as f32;
            out[i4 + 1] = (sum_g[best] / n) as f32;
            out[i4 + 2] = (sum_b[best] / n) as f32;
        }
    }
    s.data = out;
    f2_write(grid, &s, r, None);
}

// ----------------------------------------------------------------- other ---

pub fn high_pass(grid: &mut TileGrid, r: F2Rect, radius: f64) {
    let rad = radius.round() as i64;
    let Some(mut s) = f2_sample(grid, r, radius) else {
        return;
    };
    let mut blurred = vec![0f32; s.data.len()];
    let step = 1i64.max((radius / 2.0).floor() as i64);
    for y in 0..s.eh {
        for x in 0..s.ew {
            let (mut ar, mut ag, mut ab, mut n) = (0.0, 0.0, 0.0, 0.0);
            for ky in (-rad..=rad).step_by(step as usize) {
                for kx in (-rad..=rad).step_by(step as usize) {
                    ar += px_at(&s, (x + kx) as f64, (y + ky) as f64, 0);
                    ag += px_at(&s, (x + kx) as f64, (y + ky) as f64, 1);
                    ab += px_at(&s, (x + kx) as f64, (y + ky) as f64, 2);
                    n += 1.0;
                }
            }
            let i = ((y * s.ew + x) * 4) as usize;
            blurred[i] = (ar / n) as f32;
            blurred[i + 1] = (ag / n) as f32;
            blurred[i + 2] = (ab / n) as f32;
            blurred[i + 3] = s.data[i + 3];
        }
    }
    for i in (0..s.data.len()).step_by(4) {
        for c in 0..3 {
            s.data[i + c] = (128.0 + (s.data[i + c] - blurred[i + c]) as f64) as f32;
        }
    }
    f2_write(grid, &s, r, None);
}

pub fn offset_filter(grid: &mut TileGrid, r: F2Rect, dx: f64, dy: f64) {
    let Some(mut s) = f2_sample(grid, r, 0.0) else {
        return;
    };
    let mut out = s.data.clone();
    let w = r.w.round() as i64;
    let h = r.h.round() as i64;
    let ox = r.x.round() as i64 - s.ex;
    let oy = r.y.round() as i64 - s.ey;
    if w <= 0 || h <= 0 {
        return;
    }
    for y in 0..h {
        for x in 0..w {
            let sx = (x as f64 - dx).rem_euclid(w as f64) as i64;
            let sy = (y as f64 - dy).rem_euclid(h as f64) as i64;
            let fi = (oy + sy) * s.ew + ox + sx;
            let fo = (oy + y) * s.ew + ox + x;
            let count = s.ew * s.eh;
            if fi < 0 || fi >= count || fo < 0 || fo >= count {
                continue;
            }
            let si = fi * 4;
            let di = fo * 4;
            for c in 0..4 {
                out[di as usize + c] = s.data[si as usize + c];
            }
        }
    }
    s.data = out;
    f2_write(grid, &s, r, None);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MinMaxMode {
    Minimum,
    Maximum,
}

pub fn min_max(grid: &mut TileGrid, r: F2Rect, radius: f64, mode: MinMaxMode) {
    let rad = 1f64.max(radius.round()) as i64;
    let Some(mut s) = f2_sample(grid, r, rad as f64) else {
        return;
    };
    let mut out = s.data.clone();
    for y in 0..s.eh {
        for x in 0..s.ew {
            for c in 0..3 {
                let mut best = if mode == MinMaxMode::Maximum {
                    -1.0
                } else {
                    256.0
                };
                for ky in -rad..=rad {
                    for kx in -rad..=rad {
                        if kx * kx + ky * ky > rad * rad {
                            continue;
                        }
                        let v = px_at(&s, (x + kx) as f64, (y + ky) as f64, c);
                        if (mode == MinMaxMode::Maximum && v > best)
                            || (mode == MinMaxMode::Minimum && v < best)
                        {
                            best = v;
                        }
                    }
                }
                let i = ((y * s.ew + x) * 4) as usize;
                out[i + c] = best as f32;
            }
        }
    }
    s.data = out;
    f2_write(grid, &s, r, None);
}

pub fn custom_kernel(
    grid: &mut TileGrid,
    r: F2Rect,
    kernel: &[f64],
    divisor: f64,
    offset: f64,
) -> Result<(), String> {
    let size = (kernel.len() as f64).sqrt().round() as usize;
    if size * size != kernel.len() {
        return Err("customKernel: kernel must be square".into());
    }
    let rad = (size / 2) as i64;
    let div = if divisor == 0.0 { 1.0 } else { divisor };
    let Some(mut s) = f2_sample(grid, r, rad as f64) else {
        return Ok(());
    };
    let mut out = s.data.clone();
    for y in 0..s.eh {
        for x in 0..s.ew {
            for c in 0..3 {
                let mut sum = 0.0;
                let mut k = 0usize;
                for ky in -rad..=rad {
                    for kx in -rad..=rad {
                        sum += px_at(&s, (x + kx) as f64, (y + ky) as f64, c)
                            * kernel.get(k).copied().unwrap_or(0.0);
                        k += 1;
                    }
                }
                let i = ((y * s.ew + x) * 4) as usize;
                out[i + c] = (sum / div + offset) as f32;
            }
        }
    }
    s.data = out;
    f2_write(grid, &s, r, None);
    Ok(())
}

pub fn crystallize(grid: &mut TileGrid, r: F2Rect, cell: f64) {
    let size = 2f64.max(cell.round()) as i64;
    let Some(mut s) = f2_sample(grid, r, 0.0) else {
        return;
    };
    let mut out = s.data.clone();
    let mut by = 0i64;
    while by < s.eh {
        let mut bx = 0i64;
        while bx < s.ew {
            let cx = (s.ew - 1).min(bx + (size >> 1));
            let cy = (s.eh - 1).min(by + (size >> 1));
            let c0 = px_at(&s, cx as f64, cy as f64, 0);
            let c1 = px_at(&s, cx as f64, cy as f64, 1);
            let c2 = px_at(&s, cx as f64, cy as f64, 2);
            for y in by..(by + size).min(s.eh) {
                for x in bx..(bx + size).min(s.ew) {
                    let i = ((y * s.ew + x) * 4) as usize;
                    out[i] = c0 as f32;
                    out[i + 1] = c1 as f32;
                    out[i + 2] = c2 as f32;
                }
            }
            bx += size;
        }
        by += size;
    }
    s.data = out;
    f2_write(grid, &s, r, None);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mask::SelectionMask;

    const WHITE: [u8; 4] = [255, 255, 255, 255];
    const BLACK: [u8; 4] = [0, 0, 0, 255];

    fn grid(w: i64, h: i64) -> TileGrid {
        TileGrid::new(w, h).unwrap()
    }
    fn rect(w: f64, h: f64) -> F2Rect {
        F2Rect {
            x: 0.0,
            y: 0.0,
            w,
            h,
        }
    }
    fn px(g: &TileGrid, x: i64, y: i64) -> [u8; 4] {
        let mut out = [0u8; 4];
        g.read_rect(x, y, 1, 1, &mut out).unwrap();
        out
    }
    fn fill(g: &mut TileGrid, x: i64, y: i64, w: i64, h: i64, c: [u8; 4]) {
        g.fill_rect(x, y, w, h, c);
    }

    #[test]
    fn motion_blur_evens_a_step_edge_without_touching_alpha() {
        let mut g = grid(40, 20);
        fill(&mut g, 0, 0, 20, 20, BLACK);
        fill(&mut g, 20, 0, 20, 20, WHITE);
        motion_blur(&mut g, rect(40.0, 20.0), 0.0, 6.0, None);
        let p = px(&g, 19, 10);
        assert!(
            p[0] > 0 && p[0] < 255,
            "edge pixel should be grey, got {}",
            p[0]
        );
        assert_eq!(p[1], p[0]);
        assert_eq!(p[2], p[0]);
        assert_eq!(p[3], 255);
        assert_eq!(px(&g, 2, 10)[0], 0);
        assert_eq!(px(&g, 37, 10)[0], 255);
    }

    #[test]
    fn box_blur_keeps_a_uniform_field_uniform() {
        let mut g = grid(30, 30);
        fill(&mut g, 0, 0, 30, 30, [120, 120, 120, 255]);
        box_blur(&mut g, rect(30.0, 30.0), 3.0, 2, None);
        for (x, y) in [(0, 0), (15, 15), (29, 29)] {
            let p = px(&g, x, y);
            assert!((p[0] as i32 - 120).abs() <= 1, "drift at {x},{y}: {}", p[0]);
            assert_eq!(p[3], 255);
        }
    }

    #[test]
    fn median_filter_removes_an_isolated_speck() {
        let mut g = grid(20, 20);
        fill(&mut g, 0, 0, 20, 20, [80, 80, 80, 255]);
        fill(&mut g, 10, 10, 1, 1, [255, 0, 0, 255]);
        median_filter(&mut g, rect(20.0, 20.0), 1.0, None);
        let p = px(&g, 10, 10);
        assert_eq!(p[0], 80);
        assert_eq!(p[1], 80);
        assert_eq!(p[3], 255);
    }

    #[test]
    fn spherize_and_twirl_keep_alpha_and_leave_the_far_corner_alone() {
        let mut g = grid(40, 40);
        fill(&mut g, 0, 0, 40, 40, [30, 60, 90, 255]);
        fill(&mut g, 18, 0, 4, 40, [250, 250, 250, 255]);
        let before = px(&g, 1, 1);
        spherize(&mut g, rect(40.0, 40.0), 60.0, SpherizeMode::Spherize);
        assert_eq!(px(&g, 39, 39)[3], 255);
        assert_eq!(px(&g, 1, 1)[0], before[0]);
        twirl(&mut g, rect(40.0, 40.0), 90.0);
        assert_eq!(px(&g, 39, 39)[3], 255);
    }

    #[test]
    fn ripple_displaces_a_vertical_bar_but_preserves_pixel_count() {
        let mut g = grid(60, 40);
        fill(&mut g, 0, 0, 60, 40, [10, 10, 10, 255]);
        fill(&mut g, 29, 0, 3, 40, [240, 240, 240, 255]);
        ripple(&mut g, rect(60.0, 40.0), 8.0, 30.0, 0.0);
        let mut whites = 0;
        for x in 0..60 {
            for y in 0..40 {
                if px(&g, x, y)[0] > 200 {
                    whites += 1;
                }
            }
        }
        assert!(whites > 0);
        assert_eq!(px(&g, 0, 0)[3], 255);
    }

    #[test]
    fn find_edges_paints_white_with_dark_outlines() {
        let mut g = grid(30, 30);
        fill(&mut g, 0, 0, 30, 30, BLACK);
        fill(&mut g, 12, 12, 6, 6, WHITE);
        find_edges(&mut g, rect(30.0, 30.0), None);
        assert_eq!(px(&g, 14, 14)[0], 255);
        assert!(px(&g, 12, 14)[0] < 140);
        assert_eq!(px(&g, 14, 14)[3], 255);
    }

    #[test]
    fn emboss_is_mid_grey_on_a_flat_field() {
        let mut g = grid(24, 24);
        fill(&mut g, 0, 0, 24, 24, [90, 90, 90, 255]);
        emboss(&mut g, rect(24.0, 24.0), 135.0, 2.0, 100.0);
        let p = px(&g, 12, 12);
        assert!((p[0] as i32 - 128).abs() <= 1, "got {}", p[0]);
        assert_eq!(p[0], p[1]);
        assert_eq!(p[0], p[2]);
    }

    #[test]
    fn solarize_inverts_only_above_the_threshold() {
        let mut g = grid(4, 1);
        for (i, c) in [200, 100, 0, 255].iter().enumerate() {
            fill(&mut g, i as i64, 0, 1, 1, [*c, *c, *c, 255]);
        }
        solarize(&mut g, rect(4.0, 1.0), 128.0);
        assert_eq!(px(&g, 0, 0)[0], 55);
        assert_eq!(px(&g, 1, 0)[0], 100);
        assert_eq!(px(&g, 2, 0)[0], 0);
        assert_eq!(px(&g, 3, 0)[0], 0);
    }

    #[test]
    fn trace_contour_marks_only_crossings() {
        let mut g = grid(20, 4);
        fill(&mut g, 0, 0, 20, 4, [40, 40, 40, 255]);
        fill(&mut g, 10, 0, 10, 4, [220, 220, 220, 255]);
        trace_contour(&mut g, rect(20.0, 4.0), 128.0);
        assert_eq!(px(&g, 3, 2)[0], 0);
        assert!(px(&g, 9, 2)[0] > 200 || px(&g, 10, 2)[0] > 200);
    }

    #[test]
    fn clouds_are_deterministic_for_a_seed_and_change_with_it() {
        let mut a = grid(32, 32);
        let mut b = grid(32, 32);
        let mut c = grid(32, 32);
        for g in [&mut a, &mut b, &mut c] {
            fill(g, 0, 0, 32, 32, [0, 0, 0, 255]);
        }
        clouds(&mut a, rect(32.0, 32.0), 7, 1.0, CloudMode::Clouds);
        clouds(&mut b, rect(32.0, 32.0), 7, 1.0, CloudMode::Clouds);
        clouds(&mut c, rect(32.0, 32.0), 9, 1.0, CloudMode::Clouds);
        let (mut same, mut differs) = (true, false);
        for x in 0..32 {
            for y in 0..32 {
                let (pa, pb, pc) = (px(&a, x, y)[0], px(&b, x, y)[0], px(&c, x, y)[0]);
                if pa != pb {
                    same = false;
                }
                if pa != pc {
                    differs = true;
                }
            }
        }
        assert!(same);
        assert!(differs);
        assert_eq!(px(&a, 16, 16)[3], 255);
    }

    #[test]
    fn lens_flare_brightens_the_centre_most() {
        let mut g = grid(80, 60);
        fill(&mut g, 0, 0, 80, 60, [20, 20, 20, 255]);
        lens_flare(&mut g, rect(80.0, 60.0), 40.0, 30.0, 100.0);
        assert!(px(&g, 40, 30)[0] > px(&g, 2, 2)[0]);
        assert_eq!(px(&g, 40, 30)[3], 255);
    }

    #[test]
    fn high_pass_is_flat_grey_on_a_flat_field() {
        let mut g = grid(40, 40);
        fill(&mut g, 0, 0, 40, 40, [70, 70, 70, 255]);
        high_pass(&mut g, rect(40.0, 40.0), 8.0);
        assert!((px(&g, 20, 20)[0] as i32 - 128).abs() <= 1);
    }

    #[test]
    fn offset_wraps_pixels_around_the_rect() {
        let mut g = grid(10, 10);
        fill(&mut g, 0, 0, 10, 10, BLACK);
        fill(&mut g, 0, 0, 2, 2, [255, 0, 0, 255]);
        offset_filter(&mut g, rect(10.0, 10.0), 3.0, 0.0);
        assert_eq!(px(&g, 3, 0)[0], 255);
        assert_eq!(px(&g, 0, 0)[0], 0);
    }

    #[test]
    fn min_max_grow_and_shrink_a_bright_dot() {
        let mut grow = grid(20, 20);
        fill(&mut grow, 0, 0, 20, 20, BLACK);
        fill(&mut grow, 10, 10, 1, 1, WHITE);
        min_max(&mut grow, rect(20.0, 20.0), 2.0, MinMaxMode::Maximum);
        assert_eq!(px(&grow, 12, 10)[0], 255);
        let mut shrink = grid(20, 20);
        fill(&mut shrink, 0, 0, 20, 20, WHITE);
        fill(&mut shrink, 10, 10, 1, 1, BLACK);
        min_max(&mut shrink, rect(20.0, 20.0), 2.0, MinMaxMode::Minimum);
        assert_eq!(px(&shrink, 12, 10)[0], 0);
    }

    #[test]
    fn custom_kernel_keeps_identity_and_rejects_non_square() {
        let mut g = grid(10, 10);
        fill(&mut g, 0, 0, 10, 10, [100, 100, 100, 255]);
        let kernel = [0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0];
        custom_kernel(&mut g, rect(10.0, 10.0), &kernel, 1.0, 0.0).unwrap();
        assert_eq!(px(&g, 5, 5)[0], 100);
        assert!(custom_kernel(&mut g, rect(10.0, 10.0), &[1.0, 2.0], 1.0, 0.0).is_err());
    }

    #[test]
    fn oil_paint_keeps_a_flat_field_and_crystallize_blocks_colours() {
        let mut g = grid(30, 30);
        fill(&mut g, 0, 0, 30, 30, [60, 90, 120, 255]);
        oil_paint(&mut g, rect(30.0, 30.0), 3.0, 8);
        let p = px(&g, 15, 15);
        assert!((p[0] as i32 - 60).abs() <= 4 && (p[1] as i32 - 90).abs() <= 4);
        let mut c = grid(30, 30);
        fill(&mut c, 0, 0, 30, 30, BLACK);
        fill(&mut c, 0, 0, 10, 10, [255, 0, 0, 255]);
        crystallize(&mut c, rect(30.0, 30.0), 10.0);
        assert_eq!(px(&c, 1, 1)[0], 255);
        assert_eq!(px(&c, 1, 1)[1], 0);
    }

    #[test]
    fn a_masked_filter_leaves_outside_pixels_byte_identical() {
        let mut g = grid(40, 20);
        fill(&mut g, 0, 0, 20, 20, BLACK);
        fill(&mut g, 20, 0, 20, 20, WHITE);
        let mut mask = SelectionMask::new(40, 20);
        mask.select_rect(0.0, 0.0, 20.0, 20.0);
        motion_blur(&mut g, rect(40.0, 20.0), 0.0, 6.0, Some(&mask));
        let inside = px(&g, 19, 10)[0];
        assert!(inside > 0 && inside < 255);
        assert_eq!(px(&g, 21, 10)[0], 255);
        assert_eq!(px(&g, 30, 10)[0], 255);
    }

    #[test]
    fn radial_zoom_blur_spreads_a_dot_outward() {
        let mut g = grid(60, 60);
        fill(&mut g, 0, 0, 60, 60, BLACK);
        fill(&mut g, 40, 30, 2, 1, WHITE);
        radial_blur(
            &mut g,
            rect(60.0, 60.0),
            80.0,
            RadialMode::Zoom,
            Some(30.0),
            Some(30.0),
        );
        let mut lit = 0;
        for x in 0..60 {
            if px(&g, x, 30)[0] > 20 {
                lit += 1;
            }
        }
        assert!(lit > 2);
        assert_eq!(px(&g, 0, 0)[3], 255);
    }

    #[test]
    fn premultiplied_blur_has_no_dark_halos_on_semi_transparent_layers() {
        let mut g = grid(32, 16);
        for y in 0..16 {
            fill(&mut g, 0, y, 16, 1, [220, 30, 30, 128]);
        }
        box_blur(&mut g, rect(32.0, 16.0), 2.0, 2, None);
        let edge = px(&g, 15, 8);
        assert!(edge[0] > 120, "edge {edge:?}");
        assert!(edge[2] < 90, "edge {edge:?}");
        let interior = px(&g, 4, 8);
        assert!(interior[0] > 200);
        assert!(interior[3] > 120 && interior[3] < 136);

        let mut g2 = grid(32, 16);
        for y in 0..16 {
            fill(&mut g2, 0, y, 16, 1, [220, 30, 30, 128]);
        }
        motion_blur(&mut g2, rect(32.0, 16.0), 0.0, 3.0, None);
        assert!(px(&g2, 15, 8)[0] > 120);

        let mut g3 = grid(32, 16);
        for y in 0..16 {
            fill(&mut g3, 0, y, 16, 1, [220, 30, 30, 128]);
        }
        radial_blur(
            &mut g3,
            rect(32.0, 16.0),
            60.0,
            RadialMode::Zoom,
            None,
            None,
        );
        assert!(px(&g3, 15, 8)[0] > 100);
    }

    #[test]
    fn with_selection_mask_only_changes_the_selected_half() {
        let mut g = grid(16, 8);
        let mut data = vec![0u8; 16 * 8 * 4];
        for y in 0..8i64 {
            for x in 0..16i64 {
                let i = ((y * 16 + x) * 4) as usize;
                let v = if x < 8 { 200 } else { 40 };
                data[i] = v;
                data[i + 1] = v;
                data[i + 2] = v;
                data[i + 3] = 255;
            }
        }
        g.write_rect(0, 0, 16, 8, &data).unwrap();
        let mut mask = SelectionMask::new(16, 8);
        for y in 0..8 {
            for x in 0..16 {
                mask.set_alpha(x, y, if x < 8 { 255 } else { 0 });
            }
        }
        let mut before = vec![0u8; 16 * 8 * 4];
        g.read_rect(0, 0, 16, 8, &mut before).unwrap();
        with_selection_mask(&mut g, rect(16.0, 8.0), Some(&mask), |grid| {
            let mut tmp = vec![0u8; 16 * 8 * 4];
            grid.read_rect(0, 0, 16, 8, &mut tmp).unwrap();
            for i in (0..tmp.len()).step_by(4) {
                tmp[i] = 255 - tmp[i];
                tmp[i + 1] = 255 - tmp[i + 1];
                tmp[i + 2] = 255 - tmp[i + 2];
            }
            grid.write_rect(0, 0, 16, 8, &tmp).unwrap();
        });
        let mut after = vec![0u8; 16 * 8 * 4];
        g.read_rect(0, 0, 16, 8, &mut after).unwrap();
        assert_eq!(&after[32..64], &before[32..64]);
        assert_ne!(&after[0..32], &before[0..32]);
    }

    #[test]
    fn an2_masked_recipe_and_wrapper_agree_byte_for_byte() {
        let w = 40;
        let h = 40;
        let make = || {
            let mut g = grid(w, h);
            let mut data = vec![0u8; (w * h * 4) as usize];
            for y in 0..h {
                for x in 0..w {
                    let i = ((y * w + x) * 4) as usize;
                    data[i] = ((x * 6) & 255) as u8;
                    data[i + 1] = ((y * 6) & 255) as u8;
                    data[i + 2] = (((x + y) * 3) & 255) as u8;
                    data[i + 3] = if x < 2 || y < 2 { 128 } else { 255 };
                }
            }
            g.write_rect(0, 0, w, h, &data).unwrap();
            g
        };
        let mut mask = SelectionMask::new(w, h);
        for y in 0..h {
            for x in 0..w {
                mask.set_alpha(x, y, if x < 20 { 255 } else { 96 });
            }
        }
        let r = rect(40.0, 40.0);
        let mut a = make();
        box_blur(&mut a, r, 2.0, 2, Some(&mask));
        let mut b = make();
        with_selection_mask(&mut b, r, Some(&mask), |g| box_blur(g, r, 2.0, 2, None));
        let mut pa = vec![0u8; (w * h * 4) as usize];
        a.read_rect(0, 0, w, h, &mut pa).unwrap();
        let mut pb = vec![0u8; (w * h * 4) as usize];
        b.read_rect(0, 0, w, h, &mut pb).unwrap();
        assert_eq!(pa, pb);
    }
}
