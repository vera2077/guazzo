//! Select-and-Mask: edge-aware refinement of a selection.
//! Port of `src/engine/refine.ts`.
//!
//! Two deterministic passes: matte uncertain pixels against the strongest
//! inside/outside colour pair in the band, then feather only pixels that were
//! binary on the way in. Interior and exterior pixels are never touched.

use crate::jsmath::js_round;
use crate::mask::{PixelMask, Rect, SelectionMask};

#[derive(Debug, Clone, Copy)]
pub struct RefineOptions {
    /// How far to look for confident samples, and how wide the band is.
    pub radius: f64,
    /// Softening applied after matting, in pixels.
    pub feather: f64,
    /// Below this alpha a pixel counts as "outside".
    pub out_below: u8,
    /// Above this alpha a pixel counts as "inside".
    pub in_above: u8,
}

impl Default for RefineOptions {
    fn default() -> Self {
        Self {
            radius: 8.0,
            feather: 0.0,
            out_below: 26,
            in_above: 229,
        }
    }
}

/// The rectangle `refine_selection` actually touches. The work area is the
/// selection bbox grown by `radius + feather`, clamped to the mask and image.
pub fn refine_work_area(
    mask: &SelectionMask,
    radius: f64,
    feather: f64,
    width: i64,
    height: i64,
) -> Option<Rect> {
    let box_ = mask.bbox()?;
    if box_.w < 1 || box_.h < 1 {
        return None;
    }
    let pad = js_round(radius).max(1.0) as i64 + js_round(feather).max(0.0) as i64 + 2;
    let x = (box_.x - pad).max(0);
    let y = (box_.y - pad).max(0);
    let x2 = (box_.x + box_.w + pad).min(width.min(mask.width()));
    let y2 = (box_.y + box_.h + pad).min(height.min(mask.height()));
    if x2 <= x || y2 <= y {
        return None;
    }
    Some(Rect {
        x,
        y,
        w: x2 - x,
        h: y2 - y,
    })
}

/// True when the mask already carries partial coverage.
pub fn selection_has_feather(mask: &SelectionMask) -> bool {
    let mut found = false;
    mask.for_each_tile(|tile, _, _, _, _| {
        if found {
            return;
        }
        if tile.iter().any(|&a| a > 0 && a < 255) {
            found = true;
        }
    });
    found
}

/// Refine `mask` against the RGBA image in `px`. Returns a NEW mask.
pub fn refine_selection(
    mask: &SelectionMask,
    px: &[u8],
    width: i64,
    height: i64,
    opts: RefineOptions,
) -> SelectionMask {
    let radius = js_round(opts.radius).max(1.0) as i64;
    let feather = js_round(opts.feather).max(0.0) as i64;
    let out_below = opts.out_below;
    let in_above = opts.in_above;

    let w = width.min(mask.width());
    let h = height.min(mask.height());
    let mut next = SelectionMask::new(mask.width(), mask.height());

    let Some(area) = refine_work_area(mask, radius as f64, feather as f64, w, h) else {
        return next;
    };
    let rx = area.x;
    let ry = area.y;
    let rx2 = area.x + area.w;
    let ry2 = area.y + area.h;
    let rw = area.w;
    let rh = area.h;
    let idx = |x: i64, y: i64| ((y - ry) * rw + (x - rx)) as usize;

    let mut alpha = vec![0f64; (rw * rh) as usize];
    for y in ry..ry2 {
        for x in rx..rx2 {
            alpha[idx(x, y)] = mask.alpha_at(x, y) as f64 / 255.0;
        }
    }

    let at = |x: i64, y: i64| -> [u8; 3] {
        let i = ((y * width + x) * 4) as usize;
        [
            px.get(i).copied().unwrap_or(0),
            px.get(i + 1).copied().unwrap_or(0),
            px.get(i + 2).copied().unwrap_or(0),
        ]
    };

    // The band comes from the mask's SHAPE: every pixel whose 4-neighbourhood
    // straddles 50 % is a boundary; everything within radius is uncertain.
    let mut side = vec![0u8; (rw * rh) as usize];
    for y in ry..ry2 {
        for x in rx..rx2 {
            side[idx(x, y)] = if alpha[idx(x, y)] * 255.0 >= 128.0 {
                1
            } else {
                0
            };
        }
    }
    let mut uncertain = vec![0u8; (rw * rh) as usize];
    for y in ry..ry2 {
        for x in rx..rx2 {
            let here = side[idx(x, y)];
            let right = if x + 1 < rx2 {
                side[idx(x + 1, y)]
            } else {
                here
            };
            let down = if y + 1 < ry2 {
                side[idx(x, y + 1)]
            } else {
                here
            };
            if here == right && here == down {
                continue;
            }
            let y0 = (y - radius).max(ry);
            let y1 = (y + radius).min(ry2 - 1);
            let x0 = (x - radius).max(rx);
            let x1 = (x + radius).min(rx2 - 1);
            for yy in y0..=y1 {
                for xx in x0..=x1 {
                    uncertain[idx(xx, yy)] = 1;
                }
            }
        }
    }

    let mut was_hard = vec![0u8; (rw * rh) as usize];
    for (i, &a) in alpha.iter().enumerate() {
        was_hard[i] = u8::from(a == 0.0 || a == 1.0);
    }

    // Feather manufactures fractional coverage, so a mask that already has it
    // while feathering has been through this function before: fixed point.
    if feather > 0 && alpha.iter().any(|&a| a > 0.0 && a < 1.0) {
        return mask.clone();
    }

    // One anchor pair for the whole band. Per-pixel pairs flip orientation when
    // the selection itself straddles a colour edge.
    let mut ins_samples: Vec<(i64, i64)> = Vec::new();
    let mut out_samples: Vec<(i64, i64)> = Vec::new();
    const SAMPLE_CAP: usize = 96;
    let step = (1.0f64.max((((rw * rh) as f64) / SAMPLE_CAP as f64).sqrt().floor())) as i64;
    let mut y = ry;
    while y < ry2 {
        let mut x = rx;
        while x < rx2 {
            let a = alpha[idx(x, y)] * 255.0;
            if a >= in_above as f64 {
                if ins_samples.len() < SAMPLE_CAP * 2 {
                    ins_samples.push((x, y));
                }
            } else if a <= out_below as f64 && out_samples.len() < SAMPLE_CAP * 2 {
                out_samples.push((x, y));
            }
            x += step;
        }
        y += step;
    }

    let mut f_anchor: Option<[u8; 3]> = None;
    let mut b_anchor: Option<[u8; 3]> = None;
    let mut best_sep = 0.0f64;
    for &(ix, iy) in &ins_samples {
        let f = at(ix, iy);
        for &(ox, oy) in &out_samples {
            let b = at(ox, oy);
            let sep = (f[0] as f64 - b[0] as f64).powi(2)
                + (f[1] as f64 - b[1] as f64).powi(2)
                + (f[2] as f64 - b[2] as f64).powi(2);
            if sep > best_sep {
                best_sep = sep;
                f_anchor = Some(f);
                b_anchor = Some(b);
            }
        }
    }

    let mut out = alpha.clone();
    if let (Some(f), Some(b)) = (f_anchor, b_anchor) {
        if best_sep >= 1.0 {
            let dr = f[0] as f64 - b[0] as f64;
            let dg = f[1] as f64 - b[1] as f64;
            let db = f[2] as f64 - b[2] as f64;
            let len2 = dr * dr + dg * dg + db * db;
            for y in ry..ry2 {
                for x in rx..rx2 {
                    let i = idx(x, y);
                    if uncertain[i] == 0 {
                        continue;
                    }
                    // With feather on, fractional pixels are this function's own
                    // ramp from an earlier pass; leave them alone.
                    if was_hard[i] == 0 && feather > 0 {
                        continue;
                    }
                    let c = at(x, y);
                    let t = ((c[0] as f64 - b[0] as f64) * dr
                        + (c[1] as f64 - b[1] as f64) * dg
                        + (c[2] as f64 - b[2] as f64) * db)
                        / len2;
                    out[i] = t.clamp(0.0, 1.0);
                }
            }
        }
    }

    // Coverage guards: matting must never be destructive.
    if let (Some(f), Some(b)) = (f_anchor, b_anchor) {
        let dr = f[0] as f64 - b[0] as f64;
        let dg = f[1] as f64 - b[1] as f64;
        let db = f[2] as f64 - b[2] as f64;
        let len2 = dr * dr + dg * dg + db * db;
        if len2 >= 1.0 {
            let mut selected = 0u64;
            let mut kept_f = 0u64;
            let mut kept_r = 0u64;
            let mut hard_selected = 0u64;
            let mut selected_outside_band = 0u64;
            for y in ry..ry2 {
                for x in rx..rx2 {
                    let i = idx(x, y);
                    if alpha[i] < 0.5 {
                        continue;
                    }
                    selected += 1;
                    if was_hard[i] != 0 {
                        hard_selected += 1;
                    }
                    if uncertain[i] == 0 {
                        selected_outside_band += 1;
                    }
                    let c = at(x, y);
                    let t = ((c[0] as f64 - b[0] as f64) * dr
                        + (c[1] as f64 - b[1] as f64) * dg
                        + (c[2] as f64 - b[2] as f64) * db)
                        / len2;
                    if t >= 0.5 {
                        kept_f += 1;
                    }
                    if 1.0 - t >= 0.5 {
                        kept_r += 1;
                    }
                }
            }
            if hard_selected == selected && selected_outside_band == 0 {
                return mask.clone();
            }
            if selected > 0 && (kept_r >= kept_f || (kept_f as f64 / selected as f64) < 0.5) {
                return mask.clone();
            }
        }
    }

    if feather > 0 {
        let mut blurred = out.clone();
        feather_blur(&mut blurred, rw, rh, feather);
        for i in 0..out.len() {
            if uncertain[i] != 0 {
                out[i] = blurred[i];
            }
        }
    }

    // The output footprint is the input footprint: matting may adjust coverage
    // inside the selection bbox but never extend it.
    let Some(box_) = mask.bbox() else {
        return next;
    };
    let bx0 = box_.x;
    let by0 = box_.y;
    let bx1 = box_.x + box_.w;
    let by1 = box_.y + box_.h;
    for y in ry.max(by0)..ry2.min(by1) {
        for x in rx.max(bx0)..rx2.min(bx1) {
            let v = js_round(out[idx(x, y)] * 255.0);
            if v > 0.0 {
                next.set_alpha(x, y, v as u8);
            }
        }
    }
    next
}

/// Separable box blur, two passes (approximately a triangular kernel).
fn feather_blur(data: &mut [f64], w: i64, h: i64, radius: i64) {
    let mut tmp = vec![0f64; data.len()];
    let r = radius.max(1);
    for _ in 0..2 {
        for y in 0..h {
            for x in 0..w {
                let mut sum = 0.0;
                let mut n = 0i64;
                for dx in -r..=r {
                    let sx = x + dx;
                    if sx < 0 || sx >= w {
                        continue;
                    }
                    sum += data[(y * w + sx) as usize];
                    n += 1;
                }
                tmp[(y * w + x) as usize] = sum / n as f64;
            }
        }
        for x in 0..w {
            for y in 0..h {
                let mut sum = 0.0;
                let mut n = 0i64;
                for dy in -r..=r {
                    let sy = y + dy;
                    if sy < 0 || sy >= h {
                        continue;
                    }
                    sum += tmp[(sy * w + x) as usize];
                    n += 1;
                }
                data[(y * w + x) as usize] = sum / n as f64;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edge_image(w: usize, h: usize) -> Vec<u8> {
        let mut px = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                let left = x < 8;
                px[i] = if left { 255 } else { 0 };
                px[i + 2] = if left { 0 } else { 255 };
                px[i + 3] = 255;
            }
        }
        px
    }

    fn hard_rect(w: i64, h: i64, r: Rect) -> SelectionMask {
        let mut m = SelectionMask::new(w, h);
        m.select_rect(r.x as f64, r.y as f64, r.w as f64, r.h as f64);
        m
    }

    #[test]
    fn refine_snaps_a_blurred_edge_to_the_colour_boundary() {
        let px = edge_image(16, 16);
        let mut m = SelectionMask::new(16, 16);
        for y in 0..16 {
            for x in 5..=11 {
                let a = (255.0 * (1.0 - (x - 5) as f64 / 6.0)).round() as u8;
                m.set_alpha(x, y, a);
            }
        }
        let r = refine_selection(
            &m,
            &px,
            16,
            16,
            RefineOptions {
                radius: 6.0,
                ..Default::default()
            },
        );
        assert_eq!(r.alpha_at(6, 8), 255);
        assert_eq!(r.alpha_at(10, 8), 0);
    }

    #[test]
    fn interior_and_exterior_pixels_are_left_alone() {
        let px = edge_image(16, 16);
        let m = hard_rect(
            16,
            16,
            Rect {
                x: 0,
                y: 0,
                w: 8,
                h: 16,
            },
        );
        let r = refine_selection(
            &m,
            &px,
            16,
            16,
            RefineOptions {
                radius: 4.0,
                feather: 2.0,
                ..Default::default()
            },
        );
        assert_eq!(r.alpha_at(0, 0), 255);
        assert_eq!(r.alpha_at(15, 15), 0);
        assert_eq!(r.alpha_at(3, 8), 255);
    }

    #[test]
    fn feather_produces_a_gradient_across_the_boundary() {
        let px = edge_image(16, 16);
        let m = hard_rect(
            16,
            16,
            Rect {
                x: 0,
                y: 0,
                w: 8,
                h: 16,
            },
        );
        let r = refine_selection(
            &m,
            &px,
            16,
            16,
            RefineOptions {
                radius: 4.0,
                feather: 3.0,
                ..Default::default()
            },
        );
        let a7 = r.alpha_at(7, 8);
        let a8 = r.alpha_at(8, 8);
        assert!(
            a7 > 0 && a7 < 255,
            "expected partial alpha at the edge, got {a7}"
        );
        assert!(a8 < a7, "coverage must fall off outside the rect");
    }

    #[test]
    fn empty_mask_stays_empty_and_full_mask_stays_full() {
        let px = edge_image(16, 16);
        let empty = SelectionMask::new(16, 16);
        let r0 = refine_selection(&empty, &px, 16, 16, RefineOptions::default());
        assert!(r0.is_empty());
        let mut full = SelectionMask::new(16, 16);
        full.select_rect(0.0, 0.0, 16.0, 16.0);
        let r1 = refine_selection(
            &full,
            &px,
            16,
            16,
            RefineOptions {
                feather: 2.0,
                ..Default::default()
            },
        );
        assert_eq!(r1.alpha_at(8, 8), 255);
    }

    #[test]
    fn a_flat_image_with_no_colour_signal_keeps_the_original_alpha() {
        let px = vec![255u8; 16 * 16 * 4];
        let mut m = SelectionMask::new(16, 16);
        for y in 0..16 {
            for x in 0..16 {
                m.set_alpha(x, y, 128);
            }
        }
        let r = refine_selection(
            &m,
            &px,
            16,
            16,
            RefineOptions {
                radius: 4.0,
                ..Default::default()
            },
        );
        assert_eq!(r.alpha_at(8, 8), 128);
    }

    #[test]
    fn work_area_tracks_the_selection_not_the_canvas() {
        let mut mask = SelectionMask::new(16384, 16384);
        mask.select_rect(8000.0, 8000.0, 40.0, 40.0);
        let area = refine_work_area(&mask, 8.0, 6.0, 16384, 16384).unwrap();
        assert!(area.w <= 80 && area.h <= 80, "got {}x{}", area.w, area.h);
        assert!(area.x >= 7980 && area.x + area.w <= 8060);
        assert!(refine_work_area(&SelectionMask::new(64, 64), 8.0, 0.0, 64, 64).is_none());
    }

    #[test]
    fn refining_twice_does_not_creep() {
        let w = 64usize;
        let h = 64usize;
        let mut px = vec![0u8; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                let on = if x < 32 { 255 } else { 0 };
                px[i] = on;
                px[i + 1] = on;
                px[i + 2] = on;
                px[i + 3] = 255;
            }
        }
        let mut start = SelectionMask::new(w as i64, h as i64);
        start.select_rect(16.0, 16.0, 16.0, 32.0);
        let opts = RefineOptions {
            radius: 6.0,
            feather: 3.0,
            ..Default::default()
        };
        let once = refine_selection(&start, &px, w as i64, h as i64, opts);
        let twice = refine_selection(&once, &px, w as i64, h as i64, opts);
        let a = once.bbox().unwrap();
        let b = twice.bbox().unwrap();
        assert_eq!((a.x, a.y, a.w, a.h), (b.x, b.y, b.w, b.h));
    }

    #[test]
    fn a_thin_selection_is_not_erased_by_matting() {
        let px = edge_image(16, 16);
        for (x0, width) in [(4, 8), (6, 3), (7, 2), (6, 2)] {
            let mut m = SelectionMask::new(16, 16);
            m.select_rect(x0 as f64, 8.0, width as f64, 1.0);
            let r = refine_selection(
                &m,
                &px,
                16,
                16,
                RefineOptions {
                    radius: 8.0,
                    ..Default::default()
                },
            );
            for x in x0..x0 + width {
                assert!(
                    r.alpha_at(x, 8) >= 128,
                    "selected pixel x={x} of a {width}px selection came back {}",
                    r.alpha_at(x, 8)
                );
            }
        }
    }
}
