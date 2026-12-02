//! Colour Replacement brush: replace hue/saturation while keeping luma.
//! Port of `app/src/engine/colourreplace.ts`.

use crate::jsmath::js_round;
use crate::mask::PixelMask;
use crate::tile::TileGrid;

pub struct ReplaceColourOptions<'a> {
    pub radius: f64,
    pub hardness: f64,
    pub target: [u8; 3],
    pub tolerance: f64,
    pub colour: [u8; 3],
    pub clip: Option<[i64; 4]>,
    pub mask: Option<&'a dyn PixelMask>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
}

fn luma(r: f64, g: f64, b: f64) -> f64 {
    0.299 * r + 0.587 * g + 0.114 * b
}

pub fn replace_colour_dab(
    grid: &mut TileGrid,
    x: f64,
    y: f64,
    o: ReplaceColourOptions<'_>,
) -> Option<Rect> {
    let r = 1.0f64.max(o.radius);
    let x0 = 0i64.max((x - r).floor() as i64);
    let y0 = 0i64.max((y - r).floor() as i64);
    let x1 = (grid.width() as i64 - 1).min((x + r).ceil() as i64);
    let y1 = (grid.height() as i64 - 1).min((y + r).ceil() as i64);
    if x1 < x0 || y1 < y0 {
        return None;
    }
    let w = x1 - x0 + 1;
    let h = y1 - y0 + 1;
    let mut buf = vec![0u8; (w * h * 4) as usize];
    grid.read_rect(x0, y0, w, h, &mut buf).ok()?;
    let inner = r * 0f64.max(1f64.min(o.hardness));
    let [tr, tg, tb] = o.target;
    let [cr, cg, cb] = o.colour;
    let target_luma = 1.0f64.max(luma(cr as f64, cg as f64, cb as f64));
    let mut touched = false;
    for yy in 0..h {
        for xx in 0..w {
            let i = ((yy * w + xx) * 4) as usize;
            let a = buf[i + 3];
            if a == 0 {
                continue;
            }
            let gx = x0 + xx;
            let gy = y0 + yy;
            if let Some([cx, cy, cw, ch]) = o.clip {
                if gx < cx || gy < cy || gx >= cx + cw || gy >= cy + ch {
                    continue;
                }
            }
            if let Some(mask) = o.mask {
                if mask.alpha_at(gx, gy) == 0 {
                    continue;
                }
            }
            let dx = gx as f64 + 0.5 - x;
            let dy = gy as f64 + 0.5 - y;
            let d = (dx * dx + dy * dy).sqrt();
            if d > r {
                continue;
            }
            let diff = (buf[i] as f64 - tr as f64)
                .abs()
                .max((buf[i + 1] as f64 - tg as f64).abs())
                .max((buf[i + 2] as f64 - tb as f64).abs());
            if diff > o.tolerance {
                continue;
            }
            let cov = if d <= inner {
                1.0
            } else {
                1.0 - (d - inner) / 0.0001f64.max(r - inner)
            };
            if cov <= 0.0 {
                continue;
            }
            let scale = luma(buf[i] as f64, buf[i + 1] as f64, buf[i + 2] as f64) / target_luma;
            let nr = 255.0f64.min(js_round(cr as f64 * scale));
            let ng = 255.0f64.min(js_round(cg as f64 * scale));
            let nb = 255.0f64.min(js_round(cb as f64 * scale));
            for (c, n) in [nr, ng, nb].into_iter().enumerate() {
                let old = buf[i + c] as f64;
                buf[i + c] = js_round(old + (n - old) * cov).clamp(0.0, 255.0) as u8;
            }
            touched = true;
        }
    }
    if !touched {
        return None;
    }
    grid.write_rect(x0, y0, w, h, &buf).ok()?;
    Some(Rect { x: x0, y: y0, w, h })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid() -> TileGrid {
        let mut g = TileGrid::new(20, 20).unwrap();
        g.fill_rect(0, 0, 20, 20, [120, 120, 40, 255]);
        g
    }

    fn px(g: &TileGrid, x: i64, y: i64) -> [u8; 4] {
        let mut p = [0u8; 4];
        g.read_rect(x, y, 1, 1, &mut p).unwrap();
        p
    }

    #[test]
    fn replaces_matching_colour_and_keeps_luma() {
        let mut g = grid();
        let out = replace_colour_dab(
            &mut g,
            10.0,
            10.0,
            ReplaceColourOptions {
                radius: 3.0,
                hardness: 1.0,
                target: [120, 120, 40],
                tolerance: 5.0,
                colour: [40, 40, 120],
                clip: None,
                mask: None,
            },
        );
        assert!(out.is_some());
        let p = px(&g, 10, 10);
        assert!(p[2] > p[0], "expected blue-ish replacement, got {p:?}");
    }

    #[test]
    fn no_matching_colour_is_null() {
        let mut g = grid();
        let out = replace_colour_dab(
            &mut g,
            10.0,
            10.0,
            ReplaceColourOptions {
                radius: 3.0,
                hardness: 1.0,
                target: [255, 255, 255],
                tolerance: 2.0,
                colour: [0, 0, 0],
                clip: None,
                mask: None,
            },
        );
        assert!(out.is_none());
    }

    #[test]
    fn hard_dab_leaves_outside_untouched() {
        let mut g = grid();
        replace_colour_dab(
            &mut g,
            10.0,
            10.0,
            ReplaceColourOptions {
                radius: 2.0,
                hardness: 1.0,
                target: [120, 120, 40],
                tolerance: 5.0,
                colour: [40, 40, 120],
                clip: None,
                mask: None,
            },
        );
        let p = px(&g, 10, 10);
        assert!(p[2] > p[0], "expected blue-ish replacement, got {p:?}");
        assert_eq!(px(&g, 0, 0), [120, 120, 40, 255]);
    }
}
