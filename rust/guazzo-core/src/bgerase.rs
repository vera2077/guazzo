//! Background Eraser: erase only the pixels that match the colour the stroke
//! started on. Port of `app/src/engine/bgerase.ts`.

use crate::jsmath::js_round;
use crate::mask::PixelMask;
use crate::tile::TileGrid;

pub struct BgEraseOptions<'a> {
    pub radius: f64,
    pub hardness: f64,
    pub target: [u8; 3],
    pub tolerance: f64,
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

/// A layer pixel as straight RGB, or None outside the layer / fully transparent.
pub fn sample_grid_color(grid: &TileGrid, x: f64, y: f64) -> Option<[u8; 3]> {
    let mut px = [0u8; 4];
    grid.read_rect(x.floor() as i64, y.floor() as i64, 1, 1, &mut px)
        .ok()?;
    if px[3] == 0 {
        return None;
    }
    Some([px[0], px[1], px[2]])
}

/// Erase matching pixels under one dab; returns the touched rect or None.
pub fn background_erase_dab(
    grid: &mut TileGrid,
    x: f64,
    y: f64,
    o: BgEraseOptions<'_>,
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
            let dx = x0 as f64 + xx as f64 + 0.5 - x;
            let dy = y0 as f64 + yy as f64 + 0.5 - y;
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
                1.0 - (d - inner) / (r - inner)
            };
            let next = js_round(a as f64 * (1.0 - cov)).clamp(0.0, 255.0) as u8;
            buf[i + 3] = next;
            if next < a {
                touched = true;
            }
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
    use crate::mask::SelectionMask;

    fn grid() -> TileGrid {
        let mut g = TileGrid::new(20, 20).unwrap();
        g.fill_rect(0, 0, 20, 20, [200, 200, 200, 255]);
        g.fill_rect(5, 5, 3, 3, [10, 20, 30, 255]);
        g
    }

    fn alpha(g: &TileGrid, x: i64, y: i64) -> u8 {
        let mut p = [0u8; 4];
        g.read_rect(x, y, 1, 1, &mut p).unwrap();
        p[3]
    }

    #[test]
    fn erases_only_the_target_colour() {
        let mut g = grid();
        let out = background_erase_dab(
            &mut g,
            6.0,
            6.0,
            BgEraseOptions {
                radius: 3.0,
                hardness: 1.0,
                target: [10, 20, 30],
                tolerance: 10.0,
                clip: None,
                mask: None,
            },
        );
        assert!(out.is_some());
        assert_eq!(alpha(&g, 6, 6), 0);
        assert_eq!(alpha(&g, 1, 1), 255);
    }

    #[test]
    fn non_matching_colour_is_untouched() {
        let mut g = grid();
        let out = background_erase_dab(
            &mut g,
            6.0,
            6.0,
            BgEraseOptions {
                radius: 3.0,
                hardness: 1.0,
                target: [250, 250, 250],
                tolerance: 5.0,
                clip: None,
                mask: None,
            },
        );
        assert!(out.is_none());
        assert_eq!(alpha(&g, 6, 6), 255);
    }

    #[test]
    fn mask_and_clip_protect_pixels() {
        let mut g = grid();
        let mut mask = SelectionMask::new(20, 20);
        mask.select_rect(0.0, 0.0, 20.0, 20.0);
        mask.set_alpha(6, 6, 0);
        let out = background_erase_dab(
            &mut g,
            6.0,
            6.0,
            BgEraseOptions {
                radius: 3.0,
                hardness: 1.0,
                target: [10, 20, 30],
                tolerance: 10.0,
                clip: Some([0, 0, 20, 20]),
                mask: Some(&mask),
            },
        );
        // Other pixels in the blob still match, but the protected centre stays.
        assert!(out.is_some());
        assert_eq!(alpha(&g, 6, 6), 255);
    }
}
