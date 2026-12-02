//! Brush-style pixel operations that change existing pixels: dodge, burn,
//! sponge, blur, sharpen, smudge, clone and red-eye. Ported from
//! `app/src/engine/retouch.ts`.

use crate::history::StrokeSession;
use crate::jsmath::{js_round, to_u8_clamped};
use crate::mask::PixelMask;
use crate::tile::TileGrid;
use crate::TILE;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect4 {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClipRect {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}

/// Shared dab inputs. `session` records each touched tile's before-image for a
/// single undoable stroke.
pub struct RetouchDab<'a> {
    pub x: f64,
    pub y: f64,
    pub radius: f64,
    /// 0 = fully soft edge, 1 = hard edge
    pub hardness: f64,
    pub mask: Option<&'a dyn PixelMask>,
    pub clip: Option<ClipRect>,
    pub session: Option<&'a mut StrokeSession>,
}

impl<'a> RetouchDab<'a> {
    pub fn new(x: f64, y: f64, radius: f64, hardness: f64) -> Self {
        Self {
            x,
            y,
            radius,
            hardness,
            mask: None,
            clip: None,
            session: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToneRange {
    Shadows,
    Midtones,
    Highlights,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DodgeBurnMode {
    Dodge,
    Burn,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpongeMode {
    Saturate,
    Desaturate,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusMode {
    Blur,
    Sharpen,
}

pub struct DodgeBurnOptions<'a> {
    pub dab: RetouchDab<'a>,
    /// 0..1 per dab
    pub amount: f64,
    pub mode: DodgeBurnMode,
    pub range: ToneRange,
}

pub struct SpongeOptions<'a> {
    pub dab: RetouchDab<'a>,
    pub amount: f64,
    pub mode: SpongeMode,
    /// protect already-saturated pixels (Photoshop's Vibrance)
    pub vibrance: bool,
}

pub struct FocusOptions<'a> {
    pub dab: RetouchDab<'a>,
    /// 0..1
    pub strength: f64,
    pub mode: FocusMode,
}

pub struct SmudgeOptions<'a> {
    pub dab: RetouchDab<'a>,
    /// where the stroke came from — pixels are pulled along this vector
    pub from_x: f64,
    pub from_y: f64,
    pub strength: f64,
}

pub struct CloneOptions<'a> {
    pub dab: RetouchDab<'a>,
    /// offset from the painted pixel to its source pixel
    pub offset_x: i64,
    pub offset_y: i64,
    pub alpha: f64,
}

pub struct RedEyeOptions<'a> {
    pub dab: RetouchDab<'a>,
    /// 0..1 how far the pupil is darkened
    pub darken: f64,
}

/// smoothstep falloff, identical to the paint dab so brush edges match
fn weight_at(dx: f64, dy: f64, radius: f64, hardness: f64) -> f64 {
    let d = dx.hypot(dy);
    if d > radius {
        return 0.0;
    }
    let inner = radius * hardness.clamp(0.0, 1.0);
    if d <= inner {
        return 1.0;
    }
    let t = 1.0 - (d - inner) / (radius - inner).max(1e-6);
    t * t * (3.0 - 2.0 * t)
}

#[derive(Clone, Copy)]
struct Bounds {
    x0: i64,
    y0: i64,
    x1: i64,
    y1: i64,
}

fn dab_bounds(grid: &TileGrid, x: f64, y: f64, radius: f64) -> Option<Bounds> {
    let r = radius.max(1.0);
    let x0 = (x - r).floor().max(0.0) as i64;
    let y0 = (y - r).floor().max(0.0) as i64;
    let x1 = ((x + r).ceil() + 1.0).min(grid.width() as f64) as i64;
    let y1 = ((y + r).ceil() + 1.0).min(grid.height() as f64) as i64;
    if x1 <= x0 || y1 <= y0 {
        return None;
    }
    Some(Bounds { x0, y0, x1, y1 })
}

fn mask_alpha(mask: Option<&dyn PixelMask>, x: i64, y: i64) -> f64 {
    mask.map(|m| m.alpha_at(x, y) as f64 / 255.0).unwrap_or(1.0)
}

/// selection-mask alpha × rectangular selection clip
fn coverage(mask: Option<&dyn PixelMask>, clip: Option<ClipRect>, x: i64, y: i64) -> f64 {
    if let Some(c) = clip {
        if x < c.x || y < c.y || x >= c.x + c.w || y >= c.y + c.h {
            return 0.0;
        }
    }
    mask_alpha(mask, x, y)
}

/// Read a document rect into a private buffer (straight RGBA).
fn read_into(grid: &TileGrid, b: Bounds) -> Vec<u8> {
    let w = b.x1 - b.x0;
    let h = b.y1 - b.y0;
    let mut buf = vec![0u8; (w * h * 4) as usize];
    let _ = grid.read_rect(b.x0, b.y0, w, h, &mut buf);
    buf
}

/// Luminance 0..1.
fn luma01(r: u8, g: u8, b: u8) -> f64 {
    (0.3 * r as f64 + 0.59 * g as f64 + 0.11 * b as f64) / 255.0
}

fn range_gate(range: ToneRange, l: f64) -> f64 {
    match range {
        ToneRange::Shadows => (1.0 - l / 0.5).max(0.0),
        ToneRange::Highlights => ((l - 0.5) / 0.5).max(0.0),
        ToneRange::Midtones => (1.0 - (l - 0.5).abs() / 0.5).max(0.0),
    }
}

fn rect_of(b: Bounds) -> Rect4 {
    Rect4 {
        x: b.x0,
        y: b.y0,
        w: b.x1 - b.x0,
        h: b.y1 - b.y0,
    }
}

/// Lighten (dodge) or darken (burn) pixels, gated by tonal range.
pub fn dodge_burn_dab(grid: &mut TileGrid, o: DodgeBurnOptions<'_>) -> Option<Rect4> {
    let DodgeBurnOptions {
        dab,
        amount,
        mode,
        range,
    } = o;
    let b = dab_bounds(grid, dab.x, dab.y, dab.radius)?;
    if amount <= 0.0 || dab.radius <= 0.0 {
        return None;
    }
    let RetouchDab {
        x,
        y,
        radius,
        hardness,
        mask,
        clip,
        mut session,
    } = dab;
    let mut touched = false;
    grid.for_each_tile_in_rect(b.x0, b.y0, b.x1 - b.x0, b.y1 - b.y0, false, |tile, rc| {
        if let Some(s) = session.as_deref_mut() {
            s.note_tile(rc.bx / TILE as i64, rc.by / TILE as i64, tile);
        }
        let mut tile_touched = false;
        for yy in 0..rc.ch {
            let gy = rc.by + rc.cy as i64 + yy as i64;
            for xx in 0..rc.cw {
                let gx = rc.bx + rc.cx as i64 + xx as i64;
                let w = weight_at(gx as f64 + 0.5 - x, gy as f64 + 0.5 - y, radius, hardness);
                if w <= 0.0 {
                    continue;
                }
                let ma = coverage(mask, clip, gx, gy);
                if ma <= 0.0 {
                    continue;
                }
                let o4 = ((rc.cy + yy) * TILE + rc.cx + xx) * 4;
                let a = tile.data[o4 + 3];
                if a == 0 {
                    continue;
                }
                let gate = range_gate(
                    range,
                    luma01(tile.data[o4], tile.data[o4 + 1], tile.data[o4 + 2]),
                );
                let k = amount * w * ma * gate;
                if k <= 0.0 {
                    continue;
                }
                let f = match mode {
                    DodgeBurnMode::Dodge => 1.0 / (1.0 - k).max(0.05),
                    DodgeBurnMode::Burn => 1.0 - k,
                };
                for c in 0..3 {
                    let v = (tile.data[o4 + c] as f64 * f).clamp(0.0, 255.0);
                    tile.data[o4 + c] = to_u8_clamped(v);
                }
                tile_touched = true;
            }
        }
        if tile_touched {
            tile.version += 1;
            touched = true;
        }
    });
    touched.then(|| rect_of(b))
}

/// Push colour away from / toward grey.
pub fn sponge_dab(grid: &mut TileGrid, o: SpongeOptions<'_>) -> Option<Rect4> {
    let SpongeOptions {
        dab,
        amount,
        mode,
        vibrance,
    } = o;
    let b = dab_bounds(grid, dab.x, dab.y, dab.radius)?;
    if amount <= 0.0 {
        return None;
    }
    let RetouchDab {
        x,
        y,
        radius,
        hardness,
        mask,
        clip,
        mut session,
    } = dab;
    let mut touched = false;
    grid.for_each_tile_in_rect(b.x0, b.y0, b.x1 - b.x0, b.y1 - b.y0, false, |tile, rc| {
        if let Some(s) = session.as_deref_mut() {
            s.note_tile(rc.bx / TILE as i64, rc.by / TILE as i64, tile);
        }
        let mut tile_touched = false;
        for yy in 0..rc.ch {
            let gy = rc.by + rc.cy as i64 + yy as i64;
            for xx in 0..rc.cw {
                let gx = rc.bx + rc.cx as i64 + xx as i64;
                let w = weight_at(gx as f64 + 0.5 - x, gy as f64 + 0.5 - y, radius, hardness);
                if w <= 0.0 {
                    continue;
                }
                let ma = coverage(mask, clip, gx, gy);
                if ma <= 0.0 {
                    continue;
                }
                let o4 = ((rc.cy + yy) * TILE + rc.cx + xx) * 4;
                if tile.data[o4 + 3] == 0 {
                    continue;
                }
                let r = tile.data[o4] as f64;
                let g = tile.data[o4 + 1] as f64;
                let bl = tile.data[o4 + 2] as f64;
                let l = 0.3 * r + 0.59 * g + 0.11 * bl;
                let maxc = r.max(g).max(bl);
                let minc = r.min(g).min(bl);
                let sat = if maxc == 0.0 {
                    0.0
                } else {
                    (maxc - minc) / maxc
                };
                let protect = if vibrance { (1.0 - sat).max(0.15) } else { 1.0 };
                let mut k = amount * w * ma * protect;
                if mode == SpongeMode::Desaturate {
                    k = -k;
                }
                if k == 0.0 {
                    continue;
                }
                tile.data[o4] = to_u8_clamped(l + (r - l) * (1.0 + k));
                tile.data[o4 + 1] = to_u8_clamped(l + (g - l) * (1.0 + k));
                tile.data[o4 + 2] = to_u8_clamped(l + (bl - l) * (1.0 + k));
                tile_touched = true;
            }
        }
        if tile_touched {
            tile.version += 1;
            touched = true;
        }
    });
    touched.then(|| rect_of(b))
}

/// Local 3x3 gaussian blur or unsharp-mask style sharpening.
pub fn focus_dab(grid: &mut TileGrid, o: FocusOptions<'_>) -> Option<Rect4> {
    let FocusOptions {
        dab,
        strength,
        mode,
    } = o;
    let b = dab_bounds(grid, dab.x, dab.y, dab.radius)?;
    if strength <= 0.0 {
        return None;
    }
    // Read one pixel wider so the 3x3 kernel has neighbours inside the buffer.
    let big = Bounds {
        x0: (b.x0 - 1).max(0),
        y0: (b.y0 - 1).max(0),
        x1: (b.x1 + 1).min(grid.width() as i64),
        y1: (b.y1 + 1).min(grid.height() as i64),
    };
    let src = read_into(grid, big);
    let bw = (big.x1 - big.x0) as usize;
    let bh = (big.y1 - big.y0) as usize;
    let RetouchDab {
        x,
        y,
        radius,
        hardness,
        mask,
        clip,
        mut session,
    } = dab;
    let mut touched = false;
    grid.for_each_tile_in_rect(b.x0, b.y0, b.x1 - b.x0, b.y1 - b.y0, false, |tile, rc| {
        if let Some(s) = session.as_deref_mut() {
            s.note_tile(rc.bx / TILE as i64, rc.by / TILE as i64, tile);
        }
        let mut tile_touched = false;
        for yy in 0..rc.ch {
            let gy = rc.by + rc.cy as i64 + yy as i64;
            for xx in 0..rc.cw {
                let gx = rc.bx + rc.cx as i64 + xx as i64;
                let w = weight_at(gx as f64 + 0.5 - x, gy as f64 + 0.5 - y, radius, hardness);
                if w <= 0.0 {
                    continue;
                }
                let ma = coverage(mask, clip, gx, gy);
                if ma <= 0.0 {
                    continue;
                }
                let o4 = ((rc.cy + yy) * TILE + rc.cx + xx) * 4;
                if tile.data[o4 + 3] == 0 {
                    continue;
                }
                let lx = gx - big.x0;
                let ly = gy - big.y0;
                let mut spr = 0.0;
                let mut spg = 0.0;
                let mut spb = 0.0;
                let mut sa = 0.0;
                for ky in -1i64..=1 {
                    for kx in -1i64..=1 {
                        let qx = (lx + kx).clamp(0, bw as i64 - 1) as usize;
                        let qy = (ly + ky).clamp(0, bh as i64 - 1) as usize;
                        let kw = if kx == 0 && ky == 0 {
                            4.0
                        } else if kx == 0 || ky == 0 {
                            2.0
                        } else {
                            1.0
                        };
                        let q4 = (qy * bw + qx) * 4;
                        let na = src[q4 + 3] as f64 / 255.0;
                        spr += src[q4] as f64 * na * kw;
                        spg += src[q4 + 1] as f64 * na * kw;
                        spb += src[q4 + 2] as f64 * na * kw;
                        sa += na * kw;
                    }
                }
                let sr = if sa > 0.0 {
                    spr / sa
                } else {
                    tile.data[o4] as f64
                };
                let sg = if sa > 0.0 {
                    spg / sa
                } else {
                    tile.data[o4 + 1] as f64
                };
                let sb = if sa > 0.0 {
                    spb / sa
                } else {
                    tile.data[o4 + 2] as f64
                };
                let k = strength * w * ma;
                if mode == FocusMode::Blur {
                    tile.data[o4] =
                        to_u8_clamped(tile.data[o4] as f64 + (sr - tile.data[o4] as f64) * k);
                    tile.data[o4 + 1] = to_u8_clamped(
                        tile.data[o4 + 1] as f64 + (sg - tile.data[o4 + 1] as f64) * k,
                    );
                    tile.data[o4 + 2] = to_u8_clamped(
                        tile.data[o4 + 2] as f64 + (sb - tile.data[o4 + 2] as f64) * k,
                    );
                } else {
                    tile.data[o4] =
                        to_u8_clamped(tile.data[o4] as f64 + (tile.data[o4] as f64 - sr) * k);
                    tile.data[o4 + 1] = to_u8_clamped(
                        tile.data[o4 + 1] as f64 + (tile.data[o4 + 1] as f64 - sg) * k,
                    );
                    tile.data[o4 + 2] = to_u8_clamped(
                        tile.data[o4 + 2] as f64 + (tile.data[o4 + 2] as f64 - sb) * k,
                    );
                }
                tile_touched = true;
            }
        }
        if tile_touched {
            tile.version += 1;
            touched = true;
        }
    });
    touched.then(|| rect_of(b))
}

/// Drag wet pixels along the stroke, like a finger through paint.
pub fn smudge_dab(grid: &mut TileGrid, o: SmudgeOptions<'_>) -> Option<Rect4> {
    let SmudgeOptions {
        dab,
        from_x,
        from_y,
        strength,
    } = o;
    let b = dab_bounds(grid, dab.x, dab.y, dab.radius)?;
    if strength <= 0.0 {
        return None;
    }
    let dx = dab.x - from_x;
    let dy = dab.y - from_y;
    if dx == 0.0 && dy == 0.0 {
        return None;
    }
    let bw = b.x1 - b.x0;
    let bh = b.y1 - b.y0;
    let src = read_into(grid, b);
    let RetouchDab {
        x,
        y,
        radius,
        hardness,
        mask,
        clip,
        mut session,
    } = dab;
    let mut touched = false;
    grid.for_each_tile_in_rect(b.x0, b.y0, bw, bh, true, |tile, rc| {
        if let Some(s) = session.as_deref_mut() {
            s.note_tile(rc.bx / TILE as i64, rc.by / TILE as i64, tile);
        }
        let mut tile_touched = false;
        for yy in 0..rc.ch {
            let gy = rc.by + rc.cy as i64 + yy as i64;
            for xx in 0..rc.cw {
                let gx = rc.bx + rc.cx as i64 + xx as i64;
                let w = weight_at(gx as f64 + 0.5 - x, gy as f64 + 0.5 - y, radius, hardness);
                if w <= 0.0 {
                    continue;
                }
                let ma = coverage(mask, clip, gx, gy);
                if ma <= 0.0 {
                    continue;
                }
                let sx = js_round(gx as f64 - dx) as i64;
                let sy = js_round(gy as f64 - dy) as i64;
                if sx < b.x0 || sy < b.y0 || sx >= b.x1 || sy >= b.y1 {
                    continue;
                }
                let q4 = ((sy - b.y0) * bw + (sx - b.x0)) * 4;
                let o4 = ((rc.cy + yy) * TILE + rc.cx + xx) * 4;
                if tile.data[o4 + 3] == 0 && src[q4 as usize + 3] == 0 {
                    continue;
                }
                let k = strength * w * ma;
                for c in 0..4 {
                    let cur = tile.data[o4 + c] as f64;
                    let new = cur + (src[q4 as usize + c] as f64 - cur) * k;
                    tile.data[o4 + c] = to_u8_clamped(new);
                }
                tile_touched = true;
            }
        }
        if tile_touched {
            tile.version += 1;
            touched = true;
        }
    });
    touched.then(|| rect_of(b))
}

/// Clone Stamp: copy pixels from a sampled offset, straight (no colour blending).
pub fn clone_dab(grid: &mut TileGrid, o: CloneOptions<'_>) -> Option<Rect4> {
    let CloneOptions {
        dab,
        offset_x,
        offset_y,
        alpha,
    } = o;
    let b = dab_bounds(grid, dab.x, dab.y, dab.radius)?;
    if alpha <= 0.0 {
        return None;
    }
    let bw = b.x1 - b.x0;
    let bh = b.y1 - b.y0;
    let sx0 = b.x0 + offset_x;
    let sy0 = b.y0 + offset_y;
    let mut src = vec![0u8; (bw * bh * 4) as usize];
    let _ = grid.read_rect(sx0, sy0, bw, bh, &mut src);
    let RetouchDab {
        x,
        y,
        radius,
        hardness,
        mask,
        clip,
        mut session,
    } = dab;
    let mut touched = false;
    grid.for_each_tile_in_rect(b.x0, b.y0, bw, bh, true, |tile, rc| {
        if let Some(s) = session.as_deref_mut() {
            s.note_tile(rc.bx / TILE as i64, rc.by / TILE as i64, tile);
        }
        let mut tile_touched = false;
        for yy in 0..rc.ch {
            let gy = rc.by + rc.cy as i64 + yy as i64;
            for xx in 0..rc.cw {
                let gx = rc.bx + rc.cx as i64 + xx as i64;
                let w = weight_at(gx as f64 + 0.5 - x, gy as f64 + 0.5 - y, radius, hardness);
                if w <= 0.0 {
                    continue;
                }
                let ma = coverage(mask, clip, gx, gy);
                if ma <= 0.0 {
                    continue;
                }
                let q4 = (((gy - b.y0) * bw + (gx - b.x0)) * 4) as usize;
                let a = src[q4 + 3] as f64 / 255.0;
                if a <= 0.0 {
                    continue;
                }
                let k = alpha * w * ma * a;
                if k <= 0.0 {
                    continue;
                }
                let o4 = ((rc.cy + yy) * TILE + rc.cx + xx) * 4;
                for c in 0..3 {
                    let cur = tile.data[o4 + c] as f64;
                    tile.data[o4 + c] = to_u8_clamped(cur + (src[q4 + c] as f64 - cur) * k);
                }
                tile.data[o4 + 3] = tile.data[o4 + 3].max(to_u8_clamped(k * 255.0));
                tile_touched = true;
            }
        }
        if tile_touched {
            tile.version += 1;
            touched = true;
        }
    });
    touched.then(|| rect_of(b))
}

/// Neutralise the red channel inside a pupil, keep the specular highlight.
pub fn red_eye_dab(grid: &mut TileGrid, o: RedEyeOptions<'_>) -> Option<Rect4> {
    let RedEyeOptions { dab, darken } = o;
    let b = dab_bounds(grid, dab.x, dab.y, dab.radius)?;
    let RetouchDab {
        x,
        y,
        radius,
        hardness,
        mask,
        clip,
        mut session,
    } = dab;
    let mut touched = false;
    grid.for_each_tile_in_rect(b.x0, b.y0, b.x1 - b.x0, b.y1 - b.y0, false, |tile, rc| {
        if let Some(s) = session.as_deref_mut() {
            s.note_tile(rc.bx / TILE as i64, rc.by / TILE as i64, tile);
        }
        let mut tile_touched = false;
        for yy in 0..rc.ch {
            let gy = rc.by + rc.cy as i64 + yy as i64;
            for xx in 0..rc.cw {
                let gx = rc.bx + rc.cx as i64 + xx as i64;
                let mut w = weight_at(gx as f64 + 0.5 - x, gy as f64 + 0.5 - y, radius, hardness);
                if w <= 0.0 {
                    continue;
                }
                w *= coverage(mask, clip, gx, gy);
                if w <= 0.0 {
                    continue;
                }
                let o4 = ((rc.cy + yy) * TILE + rc.cx + xx) * 4;
                let r = tile.data[o4] as f64;
                let g = tile.data[o4 + 1] as f64;
                let bl = tile.data[o4 + 2] as f64;
                if r < 60.0 || r < (g + bl) * 0.6 {
                    continue;
                }
                let neutral = (g + bl) / 2.0;
                let k = ((1.0 - darken) * w).clamp(0.0, 1.0);
                tile.data[o4] = to_u8_clamped(r + (neutral - r) * w);
                tile.data[o4 + 1] = to_u8_clamped(g * (1.0 - k * 0.35));
                tile.data[o4 + 2] = to_u8_clamped(bl * (1.0 - k * 0.35));
                tile_touched = true;
            }
        }
        if tile_touched {
            tile.version += 1;
            touched = true;
        }
    });
    touched.then(|| rect_of(b))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SampledColor {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

/// Average colour under the cursor (Eyedropper sample size 1 / 3 / 5 / 11 …).
/// Pass `width == 0` for a raw pixel buffer with no row bounds.
pub fn sample_color(
    data: &[u8],
    width: usize,
    height: usize,
    x: i64,
    y: i64,
    size: i64,
) -> Option<SampledColor> {
    let half = (size.max(1)) / 2;
    let stride = if width > 0 { width } else { 1 };
    let bounded = width > 0 && height > 0;
    let mut r = 0u64;
    let mut g = 0u64;
    let mut b = 0u64;
    let mut a = 0u64;
    let mut n = 0u64;
    for dy in -half..=half {
        for dx in -half..=half {
            let px = x + dx;
            let py = y + dy;
            if bounded && (px < 0 || py < 0 || px >= width as i64 || py >= height as i64) {
                continue;
            }
            let i = (py * stride as i64 + px) * 4;
            if i < 0 || i + 3 >= data.len() as i64 {
                continue;
            }
            let al = data[i as usize + 3];
            if al == 0 {
                continue;
            }
            r += data[i as usize] as u64;
            g += data[i as usize + 1] as u64;
            b += data[i as usize + 2] as u64;
            a += al as u64;
            n += 1;
        }
    }
    if n == 0 {
        return None;
    }
    Some(SampledColor {
        r: js_round(r as f64 / n as f64) as u8,
        g: js_round(g as f64 / n as f64) as u8,
        b: js_round(b as f64 / n as f64) as u8,
        a: js_round(a as f64 / n as f64) as u8,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mask::SelectionMask;

    fn px(g: &TileGrid, x: i64, y: i64) -> [u8; 4] {
        let mut out = [0u8; 4];
        g.read_rect(x, y, 1, 1, &mut out).unwrap();
        out
    }

    fn solid(size: i64, rgba: [u8; 4]) -> TileGrid {
        let mut g = TileGrid::new(size, size).unwrap();
        g.fill_rect(0, 0, size, size, rgba);
        g
    }

    fn frame(g: &TileGrid) -> Vec<u8> {
        let mut data = vec![0u8; (g.width() * g.height() * 4) as usize];
        g.read_rect(0, 0, g.width() as i64, g.height() as i64, &mut data)
            .unwrap();
        data
    }

    #[test]
    fn dodge_lightens_burn_darkens_and_falloff_is_symmetric() {
        let mut g = solid(64, [120, 120, 120, 255]);
        let r = dodge_burn_dab(
            &mut g,
            DodgeBurnOptions {
                dab: RetouchDab::new(32.0, 32.0, 10.0, 0.5),
                amount: 0.5,
                mode: DodgeBurnMode::Dodge,
                range: ToneRange::Midtones,
            },
        );
        assert!(r.is_some());
        assert!(px(&g, 32, 32)[0] > 120);
        assert_eq!(px(&g, 26, 32)[0], px(&g, 37, 32)[0]);
        assert_eq!(px(&g, 2, 2)[0], 120);

        let mut g2 = solid(64, [120, 120, 120, 255]);
        dodge_burn_dab(
            &mut g2,
            DodgeBurnOptions {
                dab: RetouchDab::new(32.0, 32.0, 10.0, 0.5),
                amount: 0.5,
                mode: DodgeBurnMode::Burn,
                range: ToneRange::Midtones,
            },
        );
        assert!(px(&g2, 32, 32)[0] < 120);
    }

    #[test]
    fn shadows_range_ignores_white() {
        let mut g = solid(32, [250, 250, 250, 255]);
        let r = dodge_burn_dab(
            &mut g,
            DodgeBurnOptions {
                dab: RetouchDab::new(16.0, 16.0, 8.0, 1.0),
                amount: 0.8,
                mode: DodgeBurnMode::Burn,
                range: ToneRange::Shadows,
            },
        );
        assert!(r.is_none());
        assert_eq!(px(&g, 16, 16)[0], 250);
    }

    #[test]
    fn transparent_pixels_never_become_opaque() {
        let mut g = TileGrid::new(16, 16).unwrap();
        let r = dodge_burn_dab(
            &mut g,
            DodgeBurnOptions {
                dab: RetouchDab::new(8.0, 8.0, 5.0, 1.0),
                amount: 0.9,
                mode: DodgeBurnMode::Dodge,
                range: ToneRange::Midtones,
            },
        );
        assert!(r.is_none());
        assert_eq!(g.allocated(), 0);
    }

    #[test]
    fn sponge_desaturates_toward_grey() {
        let mut g = solid(32, [200, 60, 60, 255]);
        sponge_dab(
            &mut g,
            SpongeOptions {
                dab: RetouchDab::new(16.0, 16.0, 8.0, 1.0),
                amount: 0.9,
                mode: SpongeMode::Desaturate,
                vibrance: false,
            },
        );
        let p = px(&g, 16, 16);
        assert!((p[0] - p[1]) < 140);
        let l0 = 0.3 * p[0] as f64 + 0.59 * p[1] as f64 + 0.11 * p[2] as f64;
        let l1 = 0.3 * 200.0 + 0.59 * 60.0 + 0.11 * 60.0;
        assert!((l0 - l1).abs() < 6.0);
    }

    #[test]
    fn blur_reduces_edge_and_sharpen_increases_it() {
        let mut g = TileGrid::new(32, 32).unwrap();
        g.fill_rect(0, 0, 16, 32, [255, 255, 255, 255]);
        g.fill_rect(16, 0, 16, 32, [0, 0, 0, 255]);
        let before = px(&g, 16, 16)[0];
        focus_dab(
            &mut g,
            FocusOptions {
                dab: RetouchDab::new(16.0, 16.0, 8.0, 1.0),
                strength: 1.0,
                mode: FocusMode::Blur,
            },
        );
        let blurred = px(&g, 16, 16)[0];
        assert!(blurred > before && blurred < 255);

        let mut g2 = TileGrid::new(32, 32).unwrap();
        g2.fill_rect(0, 0, 16, 32, [200, 200, 200, 255]);
        g2.fill_rect(16, 0, 16, 32, [60, 60, 60, 255]);
        let before = px(&g2, 16, 16)[0] as i32;
        focus_dab(
            &mut g2,
            FocusOptions {
                dab: RetouchDab::new(16.0, 16.0, 8.0, 1.0),
                strength: 1.0,
                mode: FocusMode::Sharpen,
            },
        );
        let after = px(&g2, 16, 16)[0] as i32;
        assert!((after - 128).abs() > (before - 128).abs());
    }

    #[test]
    fn smudge_pulls_colour_along_stroke() {
        let mut g = TileGrid::new(48, 48).unwrap();
        g.fill_rect(0, 0, 24, 48, [255, 0, 0, 255]);
        g.fill_rect(24, 0, 24, 48, [0, 0, 255, 255]);
        smudge_dab(
            &mut g,
            SmudgeOptions {
                dab: RetouchDab::new(26.0, 24.0, 6.0, 1.0),
                from_x: 22.0,
                from_y: 24.0,
                strength: 0.9,
            },
        );
        assert!(px(&g, 26, 24)[0] > 30);
        assert_eq!(px(&g, 40, 24)[0], 0);
    }

    #[test]
    fn clone_copies_offset_pixels_and_keeps_transparency() {
        let mut g = TileGrid::new(64, 64).unwrap();
        g.fill_rect(4, 4, 8, 8, [10, 200, 30, 255]);
        clone_dab(
            &mut g,
            CloneOptions {
                dab: RetouchDab::new(40.0, 40.0, 6.0, 1.0),
                offset_x: -36,
                offset_y: -36,
                alpha: 1.0,
            },
        );
        let p = px(&g, 40, 40);
        assert_eq!(p[0], 10);
        assert_eq!(p[1], 200);
        assert_eq!(p[3], 255);

        let mut g2 = TileGrid::new(32, 32).unwrap();
        let r = clone_dab(
            &mut g2,
            CloneOptions {
                dab: RetouchDab::new(4.0, 4.0, 4.0, 1.0),
                offset_x: -20,
                offset_y: -20,
                alpha: 1.0,
            },
        );
        assert!(r.is_none());
    }

    #[test]
    fn red_eye_neutralises_red_but_not_grey() {
        let mut g = solid(32, [220, 40, 40, 255]);
        red_eye_dab(
            &mut g,
            RedEyeOptions {
                dab: RetouchDab::new(16.0, 16.0, 8.0, 1.0),
                darken: 0.5,
            },
        );
        assert!(px(&g, 16, 16)[0] < 120);

        let mut grey = solid(32, [120, 120, 120, 255]);
        let r = red_eye_dab(
            &mut grey,
            RedEyeOptions {
                dab: RetouchDab::new(16.0, 16.0, 8.0, 1.0),
                darken: 0.5,
            },
        );
        assert!(r.is_none());
    }

    #[test]
    fn every_dab_honours_selection_mask() {
        let mut g = solid(32, [120, 120, 120, 255]);
        let mut m = SelectionMask::new(32, 32);
        m.select_rect(0.0, 0.0, 16.0, 32.0);
        dodge_burn_dab(
            &mut g,
            DodgeBurnOptions {
                dab: RetouchDab {
                    mask: Some(&m),
                    ..RetouchDab::new(16.0, 16.0, 10.0, 1.0)
                },
                amount: 0.5,
                mode: DodgeBurnMode::Dodge,
                range: ToneRange::Midtones,
            },
        );
        assert!(px(&g, 12, 16)[0] > 120);
        assert_eq!(px(&g, 22, 16)[0], 120);
    }

    #[test]
    fn sample_color_averages_and_skips_transparent() {
        let mut g = TileGrid::new(8, 8).unwrap();
        g.fill_rect(0, 0, 8, 8, [100, 150, 200, 255]);
        g.fill_rect(0, 0, 1, 1, [255, 0, 0, 255]);
        let data = frame(&g);
        let one = sample_color(&data, 8, 8, 3, 3, 1).unwrap();
        assert_eq!([one.r, one.g, one.b], [100, 150, 200]);
        let red = sample_color(&data, 8, 8, 0, 0, 1).unwrap();
        assert_eq!([red.r, red.g, red.b], [255, 0, 0]);
        let avg = sample_color(&data, 8, 8, 0, 0, 3).unwrap();
        assert!(avg.r < 255 && avg.r > 100);
        let blank = frame(&TileGrid::new(4, 4).unwrap());
        assert!(sample_color(&blank, 4, 4, 1, 1, 1).is_none());
    }

    #[test]
    fn focus_blur_does_not_paint_dark_halos() {
        let mut g = TileGrid::new(16, 16).unwrap();
        g.fill_rect(0, 0, 8, 16, [255, 0, 0, 255]);
        focus_dab(
            &mut g,
            FocusOptions {
                dab: RetouchDab::new(8.0, 8.0, 6.0, 1.0),
                strength: 1.0,
                mode: FocusMode::Blur,
            },
        );
        let edge = px(&g, 7, 8);
        assert!(edge[0] > 150);
        assert!(edge[1] < 60 && edge[2] < 60);
    }
}
