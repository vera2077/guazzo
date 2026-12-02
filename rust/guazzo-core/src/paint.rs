//! Brush dab stamping onto a `TileGrid`.
//!
//! Port of `src/engine/paint.ts`: a dab is a disc or ellipse whose coverage is
//! composited with full blend-mode semantics. The stroke engine (spacing,
//! smoothing, pressure) lives in the UI and calls this per dab.

use crate::blend::composite_pixel;
use crate::brushsettings::grain_at;
use crate::fillpattern::{fill_pattern_colour_at, FillPattern};
use crate::history::StrokeSession;
use crate::mask::PixelMask;
use crate::tile::TileGrid;
use crate::TILE;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DabRect {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}

#[derive(Debug, Clone, Copy)]
pub struct ClipRect {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}

/// RGBA brush tip; density is the alpha channel.
pub struct TipImage {
    pub data: Vec<u8>,
    pub w: usize,
    pub h: usize,
}

impl TipImage {
    pub fn new(data: Vec<u8>, w: usize, h: usize) -> Self {
        Self { data, w, h }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Stretch {
    pub angle: f64,
    pub ratio: f64,
}

/// A grain texture plus its stamping recipe. The texture is a static
/// slice from brushsettings::grain_texture, so a stroke borrows the cached
/// tile instead of copying it per dab.
#[derive(Debug, Clone, Copy)]
pub struct GrainSpec {
    pub data: &'static [u8],
    pub scale: f64,
    pub depth: f64,
    pub invert: bool,
}

pub struct DabOptions<'a> {
    pub x: f64,
    pub y: f64,
    pub radius: f64,
    /// 0..1 fraction of the radius that is fully opaque.
    pub hardness: f64,
    /// 0..1 multiplier applied to the dab alpha.
    pub alpha: f64,
    pub color: [u8; 3],
    pub mode: &'a str,
    pub clip: Option<ClipRect>,
    pub stretch: Option<Stretch>,
    pub pattern: Option<&'a FillPattern>,
    pub pattern_scale: f64,
    pub mask: Option<&'a dyn PixelMask>,
    pub tip: Option<&'a TipImage>,
    pub dual: Option<&'a TipImage>,
    pub dual_scale: f64,
    pub ellipse: Option<Stretch>,
    pub texture: Option<&'a GrainSpec>,
    pub noise: f64,
    pub wet_edges: f64,
    pub hard: bool,
}

impl<'a> DabOptions<'a> {
    pub fn new(x: f64, y: f64, radius: f64, color: [u8; 3], mode: &'a str) -> Self {
        Self {
            x,
            y,
            radius,
            hardness: 1.0,
            alpha: 1.0,
            color,
            mode,
            clip: None,
            stretch: None,
            pattern: None,
            pattern_scale: 1.0,
            mask: None,
            tip: None,
            dual: None,
            dual_scale: 1.0,
            ellipse: None,
            texture: None,
            noise: 0.0,
            wet_edges: 0.0,
            hard: false,
        }
    }
}

/// Deterministic per-pixel hash in 0..1, for Noise.
fn pixel_noise(x: f64, y: f64) -> f64 {
    let mut h = (x as i32)
        .wrapping_mul(374_761_393)
        .wrapping_add((y as i32).wrapping_mul(668_265_263));
    h = (h ^ ((h as u32) >> 13) as i32).wrapping_mul(1_274_126_177);
    let u = (h ^ ((h as u32) >> 16) as i32) as u32;
    u as f64 / 4_294_967_296.0
}

fn finish_alpha(d: &DabOptions<'_>, mut a: f64, doc_x: f64, doc_y: f64, dist: f64) -> f64 {
    if let Some(t) = d.texture {
        a *= grain_at(t.data, doc_x, doc_y, t.scale, t.depth, t.invert);
    }
    if d.noise != 0.0 {
        a *= 1.0 + d.noise * (pixel_noise(doc_x, doc_y) - 0.5);
    }
    if d.wet_edges != 0.0 {
        let edge = if dist > 0.72 {
            ((dist - 0.72) / 0.28).min(1.0)
        } else {
            0.0
        };
        a *= 1.0 + d.wet_edges * edge * 1.1;
    }
    a.clamp(0.0, 255.0)
}

/// Bilinear sample of a tip's alpha channel at `(u,v)` in tip pixels.
fn sample_tip_alpha(t: &TipImage, u: f64, v: f64) -> f64 {
    let tw = t.w.max(1);
    let th = t.h.max(1);
    let xi = (u.floor() as i64).clamp(0, tw as i64 - 2) as usize;
    let yi = (v.floor() as i64).clamp(0, th as i64 - 2) as usize;
    let fu = (u - xi as f64).clamp(0.0, 1.0);
    let fv = (v - yi as f64).clamp(0.0, 1.0);
    let at = |x: usize, y: usize| -> f64 { t.data[(y * tw + x) * 4 + 3] as f64 };
    let a00 = at(xi, yi);
    let a10 = if tw > 1 { at(xi + 1, yi) } else { a00 };
    let a01 = if th > 1 { at(xi, yi + 1) } else { a00 };
    let a11 = if tw > 1 && th > 1 {
        at(xi + 1, yi + 1)
    } else if tw > 1 {
        a10
    } else {
        a01
    };
    a00 * (1.0 - fu) * (1.0 - fv) + a10 * fu * (1.0 - fv) + a01 * (1.0 - fu) * fv + a11 * fu * fv
}

fn intersect_clip(clip: Option<ClipRect>, mut r: DabRect) -> Option<DabRect> {
    let Some(c) = clip else { return Some(r) };
    let x0 = r.x.max(c.x);
    let y0 = r.y.max(c.y);
    let x1 = (r.x + r.w).min(c.x + c.w);
    let y1 = (r.y + r.h).min(c.y + c.h);
    r.x = x0;
    r.y = y0;
    r.w = x1 - x0;
    r.h = y1 - y0;
    if r.w <= 0 || r.h <= 0 {
        None
    } else {
        Some(r)
    }
}

fn stamp_tip_dab(
    grid: &mut TileGrid,
    d: &DabOptions<'_>,
    session: &mut Option<&mut StrokeSession>,
) -> Option<DabRect> {
    let t = d.tip?;
    let r = d.radius.max(0.5);
    let scale = (2.0 * r) / (t.w.max(t.h).max(1) as f64);
    let dw = t.w as f64 * scale;
    let dh = t.h as f64 * scale;
    let x0 = (d.x - dw / 2.0).floor() as i64;
    let y0 = (d.y - dh / 2.0).floor() as i64;
    let w = dw.ceil() as i64 + 1;
    let h = dh.ceil() as i64 + 1;
    let x1 = x0 + w;
    let y1 = y0 + h;
    if x1 <= 0 || y1 <= 0 || x0 >= grid.width() as i64 || y0 >= grid.height() as i64 {
        return None;
    }
    if let Some(c) = d.clip {
        if x0.max(c.x) >= x1.min(c.x + c.w) || y0.max(c.y) >= y1.min(c.y + c.h) {
            return None;
        }
    }
    let su = (t.w as f64 - 1.0) / (dw - 1.0).max(1.0);
    let sv = (t.h as f64 - 1.0) / (dh - 1.0).max(1.0);
    let [cr, cg, cb] = d.color;
    let mut touched = false;
    grid.for_each_tile_in_rect(x0, y0, w, h, true, |tile, rc| {
        if let Some(s) = session.as_deref_mut() {
            s.note_tile(rc.bx / TILE as i64, rc.by / TILE as i64, tile);
        }
        let td = &mut tile.data;
        for yy in 0..rc.ch {
            let doc_y = (rc.by + rc.cy as i64 + yy as i64) as f64;
            for xx in 0..rc.cw {
                let doc_x = (rc.bx + rc.cx as i64 + xx as i64) as f64;
                if let Some(c) = d.clip {
                    if doc_x < c.x as f64
                        || doc_y < c.y as f64
                        || doc_x >= (c.x + c.w) as f64
                        || doc_y >= (c.y + c.h) as f64
                    {
                        continue;
                    }
                }
                let u = (doc_x - d.x + dw / 2.0) * su;
                let v = (doc_y - d.y + dh / 2.0) * sv;
                let ta = sample_tip_alpha(t, u, v);
                if ta <= 0.5 {
                    continue;
                }
                let ma = d
                    .mask
                    .map(|m| m.alpha_at(doc_x as i64, doc_y as i64))
                    .unwrap_or(255);
                if ma == 0 {
                    continue;
                }
                let mut a = (ta / 255.0) * d.alpha * (ma as f64 / 255.0) * 255.0;
                if a <= 0.0 {
                    continue;
                }
                if let Some(dual) = d.dual {
                    let ds = d.dual_scale.clamp(0.05, 1.0);
                    let span = 2.0 * r * ds;
                    let du = ((doc_x - d.x) / span + 0.5) * (dual.w.max(1) as f64 - 1.0);
                    let dv = ((doc_y - d.y) / span + 0.5) * (dual.h.max(1) as f64 - 1.0);
                    a *= sample_tip_alpha(dual, du, dv) / 255.0;
                    if a <= 0.0 {
                        continue;
                    }
                }
                a = finish_alpha(d, a, doc_x, doc_y, ((doc_x - d.x).hypot(doc_y - d.y)) / r);
                if a <= 0.0 {
                    continue;
                }
                let tp = ((rc.cy + yy) * TILE + rc.cx + xx) * 4;
                let dst = [td[tp], td[tp + 1], td[tp + 2], td[tp + 3]];
                let src = if let Some(p) = d.pattern {
                    let ps = d.pattern_scale;
                    let c = fill_pattern_colour_at(p, (doc_x / ps) as i64, (doc_y / ps) as i64);
                    [c[0], c[1], c[2], a.round().clamp(0.0, 255.0) as u8]
                } else {
                    [cr, cg, cb, a.round().clamp(0.0, 255.0) as u8]
                };
                let out = composite_pixel(d.mode, src, dst, doc_x, doc_y);
                td[tp..tp + 4].copy_from_slice(&out);
                touched = true;
            }
        }
        tile.version = tile.version.wrapping_add(1);
    });
    if !touched {
        return None;
    }
    let rx = x0.max(0);
    let ry = y0.max(0);
    let rw = (grid.width() as i64).min(x1) - rx;
    let rh = (grid.height() as i64).min(y1) - ry;
    if rw <= 0 || rh <= 0 {
        return None;
    }
    intersect_clip(
        d.clip,
        DabRect {
            x: rx,
            y: ry,
            w: rw,
            h: rh,
        },
    )
}

/// Stamp one dab; returns the affected document rect, or `None`.
pub fn stamp_dab(
    grid: &mut TileGrid,
    d: &DabOptions<'_>,
    mut session: Option<&mut StrokeSession>,
) -> Option<DabRect> {
    if d.tip.is_some() {
        return stamp_tip_dab(grid, d, &mut session);
    }
    let r = d.radius.max(0.5);
    let stretch_ratio = d.stretch.map(|s| s.ratio).unwrap_or(1.0);
    let ellipse_ratio = d.ellipse.map(|s| s.ratio).unwrap_or(1.0);
    let total_ratio = (stretch_ratio * ellipse_ratio).clamp(0.02, 1.0);
    let total_angle =
        d.stretch.map(|s| s.angle).unwrap_or(0.0) + d.ellipse.map(|s| s.angle).unwrap_or(0.0);
    let st = if total_ratio < 0.999 {
        Some((total_angle, total_ratio))
    } else {
        None
    };
    let (ca, sa, inv_ratio2) = match st {
        Some((angle, ratio)) => (angle.cos(), angle.sin(), 1.0 / (ratio * ratio)),
        None => (1.0, 0.0, 1.0),
    };
    let x0 = if let Some((_, ratio)) = st {
        let bx = r * (ca * ca + ratio * ratio * sa * sa).sqrt();
        (d.x - bx).floor() as i64
    } else {
        (d.x - r).floor() as i64
    };
    let y0 = if let Some((_, ratio)) = st {
        let by = r * (sa * sa + ratio * ratio * ca * ca).sqrt();
        (d.y - by).floor() as i64
    } else {
        (d.y - r).floor() as i64
    };
    let bx = if st.is_some() {
        r * (ca * ca + total_ratio * total_ratio * sa * sa).sqrt()
    } else {
        r
    };
    let by = if st.is_some() {
        r * (sa * sa + total_ratio * total_ratio * ca * ca).sqrt()
    } else {
        r
    };
    let w = (2.0 * bx).ceil() as i64 + 1;
    let h = (2.0 * by).ceil() as i64 + 1;
    let x1 = x0 + w;
    let y1 = y0 + h;
    if x1 <= 0 || y1 <= 0 || x0 >= grid.width() as i64 || y0 >= grid.height() as i64 {
        return None;
    }
    if let Some(c) = d.clip {
        if x0.max(c.x) >= x1.min(c.x + c.w) || y0.max(c.y) >= y1.min(c.y + c.h) {
            return None;
        }
    }
    let inner = (r * d.hardness).max(0.001);
    let outer = r;
    let r2 = outer * outer;
    let inner2 = if inner >= outer { r2 } else { inner * inner };
    let band = outer - inner;
    let [cr, cg, cb] = d.color;
    let mut touched = false;
    grid.for_each_tile_in_rect(x0, y0, w, h, true, |tile, rc| {
        if let Some(s) = session.as_deref_mut() {
            s.note_tile(rc.bx / TILE as i64, rc.by / TILE as i64, tile);
        }
        let td = &mut tile.data;
        for yy in 0..rc.ch {
            let doc_y = (rc.by + rc.cy as i64 + yy as i64) as f64;
            for xx in 0..rc.cw {
                let doc_x = (rc.bx + rc.cx as i64 + xx as i64) as f64;
                if let Some(c) = d.clip {
                    if doc_x < c.x as f64
                        || doc_y < c.y as f64
                        || doc_x >= (c.x + c.w) as f64
                        || doc_y >= (c.y + c.h) as f64
                    {
                        continue;
                    }
                }
                let dx = doc_x - d.x;
                let dy = doc_y - d.y;
                let d2 = if st.is_some() {
                    let u = dx * ca + dy * sa;
                    let v = -dx * sa + dy * ca;
                    u * u + v * v * inv_ratio2
                } else {
                    dx * dx + dy * dy
                };
                if d2 > r2 {
                    continue;
                }
                let ma = d
                    .mask
                    .map(|m| m.alpha_at(doc_x as i64, doc_y as i64))
                    .unwrap_or(255);
                if ma == 0 {
                    continue;
                }
                let mut a = if d.hard || d2 <= inner2 {
                    d.alpha * (ma as f64 / 255.0) * 255.0
                } else {
                    let t = 1.0 - (d2.sqrt() - inner) / band;
                    t * t * (3.0 - 2.0 * t) * d.alpha * (ma as f64 / 255.0) * 255.0
                };
                if a <= 0.0 {
                    continue;
                }
                if let Some(dual) = d.dual {
                    let ds = d.dual_scale.clamp(0.05, 1.0);
                    let span = 2.0 * r * ds;
                    let du = ((doc_x - d.x) / span + 0.5) * (dual.w.max(1) as f64 - 1.0);
                    let dv = ((doc_y - d.y) / span + 0.5) * (dual.h.max(1) as f64 - 1.0);
                    a *= sample_tip_alpha(dual, du, dv) / 255.0;
                    if a <= 0.0 {
                        continue;
                    }
                }
                a = finish_alpha(d, a, doc_x, doc_y, (d2.sqrt() / outer).min(1.0));
                if a <= 0.0 {
                    continue;
                }
                let tp = ((rc.cy + yy) * TILE + rc.cx + xx) * 4;
                let dst = [td[tp], td[tp + 1], td[tp + 2], td[tp + 3]];
                let src = if let Some(p) = d.pattern {
                    let ps = d.pattern_scale;
                    let c = fill_pattern_colour_at(p, (doc_x / ps) as i64, (doc_y / ps) as i64);
                    [c[0], c[1], c[2], a.round().clamp(0.0, 255.0) as u8]
                } else {
                    [cr, cg, cb, a.round().clamp(0.0, 255.0) as u8]
                };
                let out = composite_pixel(d.mode, src, dst, doc_x, doc_y);
                td[tp..tp + 4].copy_from_slice(&out);
                touched = true;
            }
        }
        tile.version = tile.version.wrapping_add(1);
    });
    if !touched {
        return None;
    }
    let rx = x0.max(0);
    let ry = y0.max(0);
    let rw = (grid.width() as i64).min(x1) - rx;
    let rh = (grid.height() as i64).min(y1) - ry;
    if rw <= 0 || rh <= 0 {
        return None;
    }
    intersect_clip(
        d.clip,
        DabRect {
            x: rx,
            y: ry,
            w: rw,
            h: rh,
        },
    )
}

/// Spaced dab positions along a segment (inclusive of both ends).
pub fn dab_positions(x0: f64, y0: f64, x1: f64, y1: f64, spacing: f64) -> Vec<[f64; 2]> {
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len = dx.hypot(dy);
    if len == 0.0 {
        return vec![[x1, y1]];
    }
    let step = spacing.max(0.5);
    let mut out = Vec::new();
    let mut s = 0.0;
    while s <= len {
        out.push([x0 + dx * s / len, y0 + dy * s / len]);
        s += step;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::brushsettings::GrainKind;

    fn px(grid: &TileGrid, x: i64, y: i64) -> [u8; 4] {
        grid.pixel(x, y).unwrap_or([0, 0, 0, 0])
    }

    #[test]
    fn clip_outside_paints_nothing() {
        let mut g = TileGrid::new(64, 64).unwrap();
        let mut d = DabOptions::new(40.0, 40.0, 5.0, [255, 0, 0], "normal");
        d.clip = Some(ClipRect {
            x: 0,
            y: 0,
            w: 10,
            h: 10,
        });
        assert_eq!(stamp_dab(&mut g, &d, None), None);
        assert_eq!(g.allocated(), 0);
    }

    #[test]
    fn clip_straddle_paints_only_inside() {
        let mut g = TileGrid::new(64, 64).unwrap();
        let mut d = DabOptions::new(10.0, 30.0, 6.0, [255, 0, 0], "normal");
        d.hardness = 1.0;
        d.clip = Some(ClipRect {
            x: 0,
            y: 0,
            w: 12,
            h: 64,
        });
        stamp_dab(&mut g, &d, None);
        assert_eq!(px(&g, 10, 30), [255, 0, 0, 255]);
        assert_eq!(px(&g, 14, 30), [0, 0, 0, 0]);
    }

    #[test]
    fn large_dab_rect_is_the_clip() {
        let mut g = TileGrid::new(64, 64).unwrap();
        let mut d = DabOptions::new(32.0, 32.0, 40.0, [0, 255, 0], "normal");
        d.hardness = 1.0;
        d.clip = Some(ClipRect {
            x: 20,
            y: 20,
            w: 10,
            h: 10,
        });
        let r = stamp_dab(&mut g, &d, None).unwrap();
        assert_eq!(
            r,
            DabRect {
                x: 20,
                y: 20,
                w: 10,
                h: 10
            }
        );
        assert_eq!(px(&g, 25, 25), [0, 255, 0, 255]);
        assert_eq!(px(&g, 19, 25), [0, 0, 0, 0]);
        assert_eq!(px(&g, 30, 25), [0, 0, 0, 0]);
    }

    #[test]
    fn stretch_flattens_minor_axis() {
        let mut g = TileGrid::new(64, 64).unwrap();
        let mut d = DabOptions::new(50.0, 50.0, 10.0, [0, 255, 0], "normal");
        d.hardness = 0.5;
        d.stretch = Some(Stretch {
            angle: 0.0,
            ratio: 0.4,
        });
        stamp_dab(&mut g, &d, None);
        assert_eq!(px(&g, 46, 50), [0, 255, 0, 255]);
        assert_eq!(px(&g, 50, 54), [0, 0, 0, 0]);
        assert_eq!(px(&g, 54, 50), [0, 255, 0, 255]);
    }

    #[test]
    fn opaque_tip_stamps_a_square() {
        let tip = TipImage::new(vec![255; 3 * 3 * 4], 3, 3);
        let mut g = TileGrid::new(64, 64).unwrap();
        let mut d = DabOptions::new(32.0, 32.0, 4.0, [0, 255, 0], "normal");
        d.hardness = 0.5;
        d.tip = Some(&tip);
        stamp_dab(&mut g, &d, None);
        assert_eq!(px(&g, 30, 32), [0, 255, 0, 255]);
        assert_eq!(px(&g, 27, 32), [0, 0, 0, 0]);
        assert_eq!(px(&g, 32, 30), [0, 255, 0, 255]);
    }

    #[test]
    fn tip_transparency_leaves_canvas_alone() {
        let mut data = vec![0u8; 2 * 2 * 4];
        data[3] = 255;
        let tip = TipImage::new(data, 2, 2);
        let mut g = TileGrid::new(64, 64).unwrap();
        let mut d = DabOptions::new(32.0, 32.0, 8.0, [9, 9, 9], "normal");
        d.hardness = 0.5;
        d.tip = Some(&tip);
        stamp_dab(&mut g, &d, None);
        assert_eq!(px(&g, 24, 24), [9, 9, 9, 255]);
        assert_eq!(px(&g, 26, 26), [9, 9, 9, 192]);
        assert_eq!(px(&g, 39, 26), [0, 0, 0, 0]);
    }

    #[test]
    fn hardness_is_the_opaque_core_fraction() {
        let mut hard = TileGrid::new(64, 64).unwrap();
        let mut d = DabOptions::new(32.0, 32.0, 20.0, [255, 0, 0], "normal");
        d.hardness = 1.0;
        stamp_dab(&mut hard, &d, None);
        assert_eq!(px(&hard, 32, 32)[3], 255);
        assert_eq!(px(&hard, 32, 50)[3], 255);
        assert_eq!(px(&hard, 32, 54)[3], 0);

        let mut soft = TileGrid::new(64, 64).unwrap();
        d.hardness = 0.25;
        stamp_dab(&mut soft, &d, None);
        assert_eq!(px(&soft, 32, 35)[3], 255);
        let band = px(&soft, 32, 44)[3];
        assert!(band > 90 && band < 170, "band={band}");
    }

    #[test]
    fn repeated_dabs_build_up() {
        let mut g = TileGrid::new(32, 32).unwrap();
        let mut d = DabOptions::new(16.0, 16.0, 6.0, [10, 20, 200], "normal");
        d.hardness = 1.0;
        d.alpha = 0.25;
        stamp_dab(&mut g, &d, None);
        let once = px(&g, 16, 16)[3];
        stamp_dab(&mut g, &d, None);
        let twice = px(&g, 16, 16)[3];
        assert!(twice > once, "once={once} twice={twice}");
    }

    #[test]
    fn dab_positions_include_both_ends() {
        let p = dab_positions(0.0, 0.0, 10.0, 0.0, 2.5);
        assert_eq!(p.first().unwrap(), &[0.0, 0.0]);
        assert_eq!(p.last().unwrap(), &[10.0, 0.0]);
    }

    fn grain_stamped(texture: Option<&GrainSpec>) -> TileGrid {
        let mut g = TileGrid::new(64, 64).unwrap();
        let mut d = DabOptions::new(32.0, 32.0, 10.0, [255, 0, 0], "normal");
        d.hardness = 1.0;
        d.texture = texture;
        stamp_dab(&mut g, &d, None);
        g
    }

    fn alphas(g: &TileGrid) -> Vec<u8> {
        (0..64i64)
            .flat_map(|y| (0..64i64).map(move |x| (x, y)))
            .map(|(x, y)| px(g, x, y)[3])
            .collect()
    }

    #[test]
    fn grain_spec_modulates_dab_coverage_deterministically() {
        let grain = GrainSpec {
            data: crate::brushsettings::grain_texture(GrainKind::Fine),
            scale: 100.0,
            depth: 100.0,
            invert: false,
        };
        let textured = grain_stamped(Some(&grain));
        let replay = grain_stamped(Some(&grain));
        let plain = grain_stamped(None);
        let t = alphas(&textured);
        assert_eq!(t, alphas(&replay), "the same grain must replay");
        assert_ne!(t, alphas(&plain), "grain must change dab coverage");
        assert!(t.iter().any(|a| *a > 0), "grain leaves some coverage");
        assert!(t.iter().any(|a| *a < 255), "grain must modulate alpha");
    }

    #[test]
    fn ellipse_flattens_along_its_angle() {
        let mut g = TileGrid::new(64, 64).unwrap();
        let mut d = DabOptions::new(50.0, 50.0, 10.0, [0, 255, 0], "normal");
        d.hardness = 0.5;
        d.ellipse = Some(Stretch {
            angle: std::f64::consts::FRAC_PI_2,
            ratio: 0.4,
        });
        stamp_dab(&mut g, &d, None);
        assert_eq!(px(&g, 50, 54), [0, 255, 0, 255]);
        assert_eq!(px(&g, 50, 46), [0, 255, 0, 255]);
        assert_eq!(px(&g, 54, 50), [0, 0, 0, 0]);
        assert_eq!(px(&g, 46, 50), [0, 0, 0, 0]);
    }
}
