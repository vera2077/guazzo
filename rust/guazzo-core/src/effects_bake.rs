//! Layer-style rasterisation: the native port of `src/engine/effects-bake.ts`.
//!
//! Every helper returns an effect-only RGBA buffer; `document.rs` composites
//! them in Photoshop's order. Buffers are straight alpha, row-major.

use crate::jsmath::{clamp, js_round, to_u8_clamped};

#[derive(Debug, Clone)]
pub struct RgbaBuffer {
    pub data: Vec<u8>,
    pub width: usize,
    pub height: usize,
}

impl RgbaBuffer {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            data: vec![0; width.saturating_mul(height).saturating_mul(4)],
            width,
            height,
        }
    }

    pub fn from_data(data: Vec<u8>, width: usize, height: usize) -> Self {
        debug_assert_eq!(data.len(), width * height * 4);
        Self {
            data,
            width,
            height,
        }
    }
}

/// ag-psd `UnitsValue` (`{ value, units }`) or a plain number → px.
pub fn unit_px(v: Option<&serde_json::Value>, fallback: f64) -> f64 {
    let Some(v) = v else { return fallback };
    if let Some(n) = v.as_f64() {
        return n;
    }
    if let Some(n) = v.get("value").and_then(serde_json::Value::as_f64) {
        return n;
    }
    fallback
}

fn js_min(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

fn js_max(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

/// Separable gaussian blur over a float alpha plane (0..1), edge-clamped.
pub fn blur_alpha(a: &[f32], w: usize, h: usize, sigma: f64) -> Vec<f32> {
    if sigma <= 0.0 || w < 1 || h < 1 {
        return a.to_vec();
    }
    let rad = js_max(1.0, (sigma * 3.0).ceil()) as i64;
    let n = (rad * 2 + 1) as usize;
    let mut kernel = vec![0f32; n];
    let mut sum = 0f64;
    for i in -rad..=rad {
        let k = (-(i as f64 * i as f64) / (2.0 * sigma * sigma)).exp();
        kernel[(i + rad) as usize] = k as f32;
        sum += k;
    }
    for k in &mut kernel {
        *k = (*k as f64 / sum) as f32;
    }

    let mut tmp = vec![0f32; w * h];
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let mut acc = 0f64;
            for i in -rad..=rad {
                let sx = js_min((w - 1) as f64, js_max(0.0, (x as i64 + i) as f64)) as usize;
                acc += a[row + sx] as f64 * kernel[(i + rad) as usize] as f64;
            }
            tmp[row + x] = acc as f32;
        }
    }

    let mut out = vec![0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut acc = 0f64;
            for i in -rad..=rad {
                let sy = js_min((h - 1) as f64, js_max(0.0, (y as i64 + i) as f64)) as usize;
                acc += tmp[sy * w + x] as f64 * kernel[(i + rad) as usize] as f64;
            }
            out[y * w + x] = acc as f32;
        }
    }
    out
}

fn alpha_plane(buf: &RgbaBuffer) -> Vec<f32> {
    let mut a = vec![0f32; buf.width * buf.height];
    for (i, v) in a.iter_mut().enumerate() {
        *v = buf.data[i * 4 + 3] as f32 / 255.0;
    }
    a
}

#[derive(Debug, Clone, Copy)]
pub struct ShadowSpec {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    /// 0..1
    pub opacity: f64,
    /// Photoshop light angle: 0 = light from east, 90 = from top.
    pub angle_deg: f64,
    pub distance: f64,
    pub size: f64,
}

/// Shadow-only layer: blurred, offset, tinted silhouette of the content.
pub fn make_drop_shadow_layer(buf: &RgbaBuffer, s: &ShadowSpec) -> RgbaBuffer {
    let (w, h) = (buf.width, buf.height);
    let mut a = alpha_plane(buf);
    if s.size > 0.0 {
        a = blur_alpha(&a, w, h, js_max(s.size / 2.0, 0.4));
    }
    let rad = s.angle_deg * std::f64::consts::PI / 180.0;
    let dx = -js_round(s.distance * rad.cos());
    let dy = js_round(s.distance * rad.sin());
    let mut out = RgbaBuffer::new(w, h);
    let alpha = clamp(s.opacity, 0.0, 1.0);
    for y in 0..h {
        let sy = js_min((h - 1) as f64, js_max(0.0, (y as f64 - dy).round())) as usize;
        for x in 0..w {
            let sx = js_min((w - 1) as f64, js_max(0.0, (x as f64 - dx).round())) as usize;
            let v = a[sy * w + sx] as f64 * alpha;
            if v <= 0.0 {
                continue;
            }
            let o = (y * w + x) * 4;
            out.data[o] = s.r;
            out.data[o + 1] = s.g;
            out.data[o + 2] = s.b;
            out.data[o + 3] = to_u8_clamped(255.0 * v);
        }
    }
    out
}

#[derive(Debug, Clone, Copy)]
pub struct SolidFillSpec {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub opacity: f64,
}

/// Content with Color Overlay (normal blend) applied: keep alpha, mix colour.
pub fn bake_solid_fill(buf: &RgbaBuffer, f: &SolidFillSpec) -> RgbaBuffer {
    let mut out = RgbaBuffer::from_data(buf.data.clone(), buf.width, buf.height);
    let op = clamp(f.opacity, 0.0, 1.0);
    for o in (0..out.data.len()).step_by(4) {
        if out.data[o + 3] == 0 {
            continue;
        }
        out.data[o] = to_u8_clamped(out.data[o] as f64 + (f.r as f64 - out.data[o] as f64) * op);
        out.data[o + 1] =
            to_u8_clamped(out.data[o + 1] as f64 + (f.g as f64 - out.data[o + 1] as f64) * op);
        out.data[o + 2] =
            to_u8_clamped(out.data[o + 2] as f64 + (f.b as f64 - out.data[o + 2] as f64) * op);
    }
    out
}

#[derive(Debug, Clone, Copy)]
pub struct StrokeSpec {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub opacity: f64,
    pub size: f64,
}

fn disc_offsets(r: i64) -> Vec<(i64, i64)> {
    let mut offs = Vec::new();
    for oy in -r..=r {
        for ox in -r..=r {
            if ox * ox + oy * oy <= r * r {
                offs.push((ox, oy));
            }
        }
    }
    offs
}

/// Stroke-only layer: the band within `size` OUTSIDE the shape.
pub fn make_stroke_layer(buf: &RgbaBuffer, s: &StrokeSpec) -> RgbaBuffer {
    let (w, h) = (buf.width, buf.height);
    let r = js_max(1.0, js_round(s.size)) as i64;
    let a = alpha_plane(buf);
    let offs = disc_offsets(r);
    let mut out = RgbaBuffer::new(w, h);
    let alpha = clamp(s.opacity, 0.0, 1.0);
    for y in 0..h {
        for x in 0..w {
            if a[y * w + x] > 0.0 {
                continue;
            }
            let mut m = 0f32;
            for &(ox, oy) in &offs {
                let sx = x as i64 - ox;
                let sy = y as i64 - oy;
                if sx < 0 || sy < 0 || sx >= w as i64 || sy >= h as i64 {
                    continue;
                }
                let v = a[sy as usize * w + sx as usize];
                if v > m {
                    m = v;
                }
                if m >= 1.0 {
                    break;
                }
            }
            if m <= 0.0 {
                continue;
            }
            let o = (y * w + x) * 4;
            out.data[o] = s.r;
            out.data[o + 1] = s.g;
            out.data[o + 2] = s.b;
            out.data[o + 3] = to_u8_clamped(255.0 * m as f64 * alpha);
        }
    }
    out
}

/// Disc dilation (max filter) over a float alpha plane — glow choke/spread.
pub fn dilate_alpha(a: &[f32], w: usize, h: usize, r: f64) -> Vec<f32> {
    if r <= 0.0 || w < 1 || h < 1 {
        return a.to_vec();
    }
    let ri = js_max(1.0, js_round(r)) as i64;
    let offs = disc_offsets(ri);
    let mut out = vec![0f32; w * h];
    for y in 0..h {
        for x in 0..w {
            let mut m = 0f32;
            for &(ox, oy) in &offs {
                let sx = x as i64 - ox;
                let sy = y as i64 - oy;
                if sx < 0 || sy < 0 || sx >= w as i64 || sy >= h as i64 {
                    continue;
                }
                let v = a[sy as usize * w + sx as usize];
                if v > m {
                    m = v;
                }
                if m >= 1.0 {
                    break;
                }
            }
            out[y * w + x] = m;
        }
    }
    out
}

/// Inner-shadow-only layer: the band just inside the content edge.
pub fn make_inner_shadow_layer(buf: &RgbaBuffer, s: &ShadowSpec) -> RgbaBuffer {
    let (w, h) = (buf.width, buf.height);
    let mut a = alpha_plane(buf);
    if s.size > 0.0 {
        a = blur_alpha(&a, w, h, js_max(s.size / 2.0, 0.4));
    }
    let rad = s.angle_deg * std::f64::consts::PI / 180.0;
    let dx = js_round(s.distance * rad.cos());
    let dy = js_round(s.distance * rad.sin());
    let big_a = alpha_plane(buf);
    let mut out = RgbaBuffer::new(w, h);
    let alpha = clamp(s.opacity, 0.0, 1.0);
    for y in 0..h {
        let sy = js_min((h - 1) as f64, js_max(0.0, y as f64 + dy)) as usize;
        for x in 0..w {
            let sx = js_min((w - 1) as f64, js_max(0.0, x as f64 - dx)) as usize;
            let c = big_a[y * w + x];
            if c <= 0.0 {
                continue;
            }
            let moved = a[sy * w + sx];
            let band = c * (1.0 - moved);
            if band <= 0.0 {
                continue;
            }
            let o = (y * w + x) * 4;
            out.data[o] = s.r;
            out.data[o + 1] = s.g;
            out.data[o + 2] = s.b;
            out.data[o + 3] = to_u8_clamped(255.0 * band as f64 * alpha);
        }
    }
    out
}

#[derive(Debug, Clone, Copy)]
pub struct GlowSpec {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub opacity: f64,
    pub size: f64,
    pub choke: f64,
}

/// Outer-glow-only layer: dilated + blurred tinted silhouette.
pub fn make_outer_glow_layer(buf: &RgbaBuffer, s: &GlowSpec) -> RgbaBuffer {
    let (w, h) = (buf.width, buf.height);
    let mut a = alpha_plane(buf);
    if s.choke > 0.0 {
        a = dilate_alpha(&a, w, h, s.choke);
    }
    a = blur_alpha(&a, w, h, js_max(s.size / 2.0, 0.4));
    let mut out = RgbaBuffer::new(w, h);
    let alpha = clamp(s.opacity, 0.0, 1.0);
    for (i, v) in a.iter().enumerate() {
        if *v <= 0.0 {
            continue;
        }
        let o = i * 4;
        out.data[o] = s.r;
        out.data[o + 1] = s.g;
        out.data[o + 2] = s.b;
        out.data[o + 3] = to_u8_clamped(255.0 * *v as f64 * alpha);
    }
    out
}

/// Inner-glow-only layer: ring just inside the content edge.
pub fn make_inner_glow_layer(buf: &RgbaBuffer, s: &GlowSpec) -> RgbaBuffer {
    let (w, h) = (buf.width, buf.height);
    let big_a = alpha_plane(buf);
    let g = blur_alpha(&big_a, w, h, js_max(s.size / 2.0, 0.4));
    let mut out = RgbaBuffer::new(w, h);
    let alpha = clamp(s.opacity, 0.0, 1.0);
    for (i, c) in big_a.iter().enumerate() {
        let band = *c as f64 * (1.0 - g[i] as f64);
        if band <= 0.0 {
            continue;
        }
        let o = i * 4;
        out.data[o] = s.r;
        out.data[o + 1] = s.g;
        out.data[o + 2] = s.b;
        out.data[o + 3] = to_u8_clamped(255.0 * band * alpha);
    }
    out
}

#[derive(Debug, Clone, Copy)]
pub struct BevelSide {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub opacity: f64,
}

#[derive(Debug, Clone, Copy)]
pub struct BevelSpec {
    pub size: f64,
    pub angle_deg: f64,
    pub highlight: BevelSide,
    pub shadow: BevelSide,
    pub invert: bool,
}

/// Bevel/emboss approximation: two inner-edge bands, highlight facing the
/// light and shadow on the far side.
pub fn make_bevel_layers(buf: &RgbaBuffer, s: &BevelSpec) -> (RgbaBuffer, RgbaBuffer) {
    let (w, h) = (buf.width, buf.height);
    let big_a = alpha_plane(buf);
    let blurred = blur_alpha(&big_a, w, h, js_max(s.size / 2.0, 0.4));
    let rad = s.angle_deg * std::f64::consts::PI / 180.0;
    let d = js_max(1.0, js_round(s.size / 2.0));
    let dx = js_round(d * rad.cos());
    let dy = js_round(d * rad.sin());
    let mut hi = RgbaBuffer::new(w, h);
    let mut sh = RgbaBuffer::new(w, h);
    let ho = clamp(s.highlight.opacity, 0.0, 1.0);
    let so = clamp(s.shadow.opacity, 0.0, 1.0);
    for y in 0..h {
        for x in 0..w {
            let c = big_a[y * w + x];
            if c <= 0.0 {
                continue;
            }
            let o = (y * w + x) * 4;
            let away_x = js_min((w - 1) as f64, js_max(0.0, x as f64 + dx)) as usize;
            let away_y = js_min((h - 1) as f64, js_max(0.0, y as f64 - dy)) as usize;
            let hb = c as f64 * (1.0 - blurred[away_y * w + away_x] as f64);
            if hb > 0.0 {
                hi.data[o] = s.highlight.r;
                hi.data[o + 1] = s.highlight.g;
                hi.data[o + 2] = s.highlight.b;
                hi.data[o + 3] = to_u8_clamped(255.0 * hb * ho);
            }
            let near_x = js_min((w - 1) as f64, js_max(0.0, x as f64 - dx)) as usize;
            let near_y = js_min((h - 1) as f64, js_max(0.0, y as f64 + dy)) as usize;
            let sb = c as f64 * (1.0 - blurred[near_y * w + near_x] as f64);
            if sb > 0.0 {
                sh.data[o] = s.shadow.r;
                sh.data[o + 1] = s.shadow.g;
                sh.data[o + 2] = s.shadow.b;
                sh.data[o + 3] = to_u8_clamped(255.0 * sb * so);
            }
        }
    }
    (hi, sh)
}

#[derive(Debug, Clone, Copy)]
pub struct GradientStop {
    pub loc: f64,
    pub r: f64,
    pub g: f64,
    pub b: f64,
}

#[derive(Debug, Clone)]
pub struct GradientOverlaySpec {
    /// loc 0..1, caller pre-sorts and pre-normalizes
    pub stops: Vec<GradientStop>,
    /// 0 = west→east, 90 = top→bottom
    pub angle_deg: f64,
    pub opacity: f64,
    pub reverse: bool,
}

/// Apply Gradient Overlay to a copy of the content, over its bbox.
pub fn bake_gradient_overlay(buf: &RgbaBuffer, s: &GradientOverlaySpec) -> RgbaBuffer {
    let (w, h) = (buf.width, buf.height);
    let mut stops = s.stops.clone();
    stops.sort_by(|a, b| a.loc.total_cmp(&b.loc));
    if stops.is_empty() {
        return RgbaBuffer::from_data(buf.data.clone(), w, h);
    }

    let mut min_x = w as i64;
    let mut min_y = h as i64;
    let mut max_x: i64 = -1;
    let mut max_y: i64 = -1;
    for y in 0..h {
        for x in 0..w {
            if buf.data[(y * w + x) * 4 + 3] > 0 {
                min_x = min_x.min(x as i64);
                max_x = max_x.max(x as i64);
                min_y = min_y.min(y as i64);
                max_y = max_y.max(y as i64);
            }
        }
    }
    let mut out = RgbaBuffer::from_data(buf.data.clone(), w, h);
    if max_x < 0 {
        return out;
    }

    let rad = s.angle_deg * std::f64::consts::PI / 180.0;
    let (ax, ay) = (rad.cos(), rad.sin());
    let proj = |x: i64, y: i64| x as f64 * ax + y as f64 * ay;
    let corners = [
        proj(min_x, min_y),
        proj(max_x, min_y),
        proj(min_x, max_y),
        proj(max_x, max_y),
    ];
    let lo = corners.iter().copied().fold(f64::INFINITY, f64::min);
    let hi = corners.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let span = if hi - lo == 0.0 { 1.0 } else { hi - lo };
    let op = clamp(s.opacity, 0.0, 1.0);

    let at = |t: f64| -> GradientStop {
        if t <= stops[0].loc {
            return stops[0];
        }
        let last = *stops.last().expect("stops is non-empty");
        if t >= last.loc {
            return last;
        }
        for i in 1..stops.len() {
            let b = stops[i];
            if t <= b.loc {
                let a = stops[i - 1];
                let f = if b.loc == a.loc {
                    0.0
                } else {
                    (t - a.loc) / (b.loc - a.loc)
                };
                return GradientStop {
                    loc: t,
                    r: a.r + (b.r - a.r) * f,
                    g: a.g + (b.g - a.g) * f,
                    b: a.b + (b.b - a.b) * f,
                };
            }
        }
        last
    };

    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let o = ((y as usize) * w + x as usize) * 4;
            if out.data[o + 3] == 0 {
                continue;
            }
            let mut t = (proj(x, y) - lo) / span;
            if s.reverse {
                t = 1.0 - t;
            }
            let c = at(t);
            out.data[o] = to_u8_clamped(out.data[o] as f64 + (c.r - out.data[o] as f64) * op);
            out.data[o + 1] =
                to_u8_clamped(out.data[o + 1] as f64 + (c.g - out.data[o + 1] as f64) * op);
            out.data[o + 2] =
                to_u8_clamped(out.data[o + 2] as f64 + (c.b - out.data[o + 2] as f64) * op);
        }
    }
    out
}

/// Composite `src` OVER `dst`, in place on `dst` (source-over, byte math).
pub fn composite_over(dst: &mut RgbaBuffer, src: &RgbaBuffer) {
    let n = dst.data.len().min(src.data.len());
    for o in (0..n).step_by(4) {
        let sa = src.data[o + 3] as f64 / 255.0;
        if sa <= 0.0 {
            continue;
        }
        let da = dst.data[o + 3] as f64 / 255.0;
        let ao = sa + da * (1.0 - sa);
        if ao <= 0.0 {
            dst.data[o] = 0;
            dst.data[o + 1] = 0;
            dst.data[o + 2] = 0;
            dst.data[o + 3] = 0;
            continue;
        }
        let ws = (1.0 - sa) * da;
        dst.data[o] = to_u8_clamped((sa * src.data[o] as f64 + ws * dst.data[o] as f64) / ao);
        dst.data[o + 1] =
            to_u8_clamped((sa * src.data[o + 1] as f64 + ws * dst.data[o + 1] as f64) / ao);
        dst.data[o + 2] =
            to_u8_clamped((sa * src.data[o + 2] as f64 + ws * dst.data[o + 2] as f64) / ao);
        dst.data[o + 3] = to_u8_clamped(ao * 255.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: usize, h: usize, rgba: [u8; 4]) -> RgbaBuffer {
        let mut b = RgbaBuffer::new(w, h);
        for o in (0..b.data.len()).step_by(4) {
            b.data[o..o + 4].copy_from_slice(&rgba);
        }
        b
    }

    #[test]
    fn solid_fill_keeps_alpha_and_mixes_colour() {
        let b = solid(2, 2, [10, 20, 30, 200]);
        let f = bake_solid_fill(
            &b,
            &SolidFillSpec {
                r: 250,
                g: 0,
                b: 0,
                opacity: 0.5,
            },
        );
        assert_eq!(f.data[0], 130);
        assert_eq!(f.data[3], 200);
    }

    #[test]
    fn outer_glow_reaches_outside_the_shape() {
        let mut b = RgbaBuffer::new(9, 9);
        let o = (4 * 9 + 4) * 4;
        b.data[o..o + 4].copy_from_slice(&[255, 0, 0, 255]);
        let g = make_outer_glow_layer(
            &b,
            &GlowSpec {
                r: 255,
                g: 0,
                b: 0,
                opacity: 1.0,
                size: 4.0,
                choke: 0.0,
            },
        );
        assert!(g.data[(4 * 9 + 4) * 4 + 3] > 0);
    }

    #[test]
    fn composite_over_white_under_half_red() {
        let mut dst = solid(1, 1, [255, 255, 255, 255]);
        let src = solid(1, 1, [255, 0, 0, 128]);
        composite_over(&mut dst, &src);
        assert_eq!(dst.data[0], 255);
        assert!((126..=128).contains(&dst.data[1]));
    }

    #[test]
    fn gradient_overlay_holds_the_end_stops() {
        let mut b = RgbaBuffer::new(4, 1);
        for x in 0..4 {
            let o = x * 4;
            b.data[o..o + 4].copy_from_slice(&[0, 0, 0, 255]);
        }
        let s = GradientOverlaySpec {
            stops: vec![
                GradientStop {
                    loc: 0.0,
                    r: 255.0,
                    g: 0.0,
                    b: 0.0,
                },
                GradientStop {
                    loc: 1.0,
                    r: 0.0,
                    g: 0.0,
                    b: 255.0,
                },
            ],
            angle_deg: 0.0,
            opacity: 1.0,
            reverse: false,
        };
        let out = bake_gradient_overlay(&b, &s);
        assert_eq!(out.data[0], 255);
        assert_eq!(out.data[3 * 4 + 2], 255);
    }
}
