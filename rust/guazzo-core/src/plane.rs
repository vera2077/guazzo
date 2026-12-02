//! Whole-rectangle source-over fill. Port of `app/src/engine/plane.ts`.
//!
//! The controller used to carry its own copy of this loop; keeping it here means
//! the blend maths exists once and is tested.

use crate::blend::composite_pixel_f64;
use crate::jsmath::to_u8_clamped;
use crate::mask::PixelMask;
use crate::tile::TileGrid;

#[derive(Clone, Copy, Debug)]
pub struct FillColor {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

#[derive(Clone, Copy, Debug)]
pub struct FillRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

#[derive(Default)]
pub struct FillOptions<'a> {
    pub opacity: Option<f64>,
    pub mask: Option<&'a dyn PixelMask>,
    pub mode: Option<&'a str>,
}

/// Fill `rect` (clipped to the grid); returns the number of pixels touched.
pub fn fill_plane(
    grid: &mut TileGrid,
    rect: FillRect,
    color: FillColor,
    opts: FillOptions<'_>,
) -> u64 {
    let x0 = 0i64.max(rect.x.floor() as i64);
    let y0 = 0i64.max(rect.y.floor() as i64);
    let x1 = (grid.width() as i64).min((rect.x + rect.w).ceil() as i64);
    let y1 = (grid.height() as i64).min((rect.y + rect.h).ceil() as i64);
    if x1 <= x0 || y1 <= y0 {
        return 0;
    }
    let opacity = opts.opacity.unwrap_or(1.0).clamp(0.0, 1.0);
    let mode = opts.mode.unwrap_or("normal");
    let sa = color.a * opacity;
    if sa <= 0.0 {
        return 0;
    }
    let mask = opts.mask;
    let mut touched = 0u64;
    grid.for_each_tile_in_rect(x0, y0, x1 - x0, y1 - y0, true, |tile, tr| {
        for yy in 0..tr.ch {
            for xx in 0..tr.cw {
                let gx = tr.bx + tr.cx as i64 + xx as i64;
                let gy = tr.by + tr.cy as i64 + yy as i64;
                let ma = if let Some(m) = mask {
                    m.alpha_at(gx, gy) as f64 / 255.0
                } else {
                    1.0
                };
                if ma <= 0.0 {
                    continue;
                }
                let s = sa * ma;
                let o = (tr.cy + yy) * crate::TILE * 4 + (tr.cx + xx) * 4;
                let da = tile.data[o + 3];
                let src = [color.r, color.g, color.b, s];
                let dst = [
                    tile.data[o] as f64,
                    tile.data[o + 1] as f64,
                    tile.data[o + 2] as f64,
                    da as f64,
                ];
                let mut out = [0f64; 4];
                composite_pixel_f64(mode, src, dst, &mut out, gx as f64, gy as f64);
                tile.data[o] = to_u8_clamped(out[0]);
                tile.data[o + 1] = to_u8_clamped(out[1]);
                tile.data[o + 2] = to_u8_clamped(out[2]);
                tile.data[o + 3] = to_u8_clamped(out[3]);
                touched += 1;
            }
        }
        tile.version = tile.version.wrapping_add(1);
    });
    touched
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mask::SelectionMask;

    fn px(g: &TileGrid, x: i64, y: i64) -> [u8; 4] {
        let mut p = [0u8; 4];
        g.read_rect(x, y, 1, 1, &mut p).unwrap();
        p
    }

    #[test]
    fn covers_rect_and_leaves_rest_untouched() {
        let mut g = TileGrid::new(20, 20).unwrap();
        let n = fill_plane(
            &mut g,
            FillRect {
                x: 2.0,
                y: 3.0,
                w: 4.0,
                h: 5.0,
            },
            FillColor {
                r: 10.0,
                g: 20.0,
                b: 30.0,
                a: 255.0,
            },
            FillOptions::default(),
        );
        assert_eq!(n, 20);
        assert_eq!(px(&g, 2, 3), [10, 20, 30, 255]);
        assert_eq!(px(&g, 5, 7), [10, 20, 30, 255]);
        assert_eq!(px(&g, 6, 7), [0, 0, 0, 0]);
        assert_eq!(px(&g, 1, 3), [0, 0, 0, 0]);
    }

    #[test]
    fn opacity_scales_over_existing() {
        let mut g = TileGrid::new(8, 8).unwrap();
        g.fill_rect(0, 0, 8, 8, [255, 255, 255, 255]);
        fill_plane(
            &mut g,
            FillRect {
                x: 0.0,
                y: 0.0,
                w: 8.0,
                h: 8.0,
            },
            FillColor {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 255.0,
            },
            FillOptions {
                opacity: Some(0.5),
                ..Default::default()
            },
        );
        let p = px(&g, 4, 4);
        assert!(p[0] > 126 && p[0] < 130, "expected ~128, got {}", p[0]);
        assert_eq!(p[3], 255);
    }

    #[test]
    fn colour_alpha_and_opacity_multiply() {
        let mut g = TileGrid::new(4, 4).unwrap();
        let n = fill_plane(
            &mut g,
            FillRect {
                x: 0.0,
                y: 0.0,
                w: 2.0,
                h: 2.0,
            },
            FillColor {
                r: 200.0,
                g: 0.0,
                b: 0.0,
                a: 128.0,
            },
            FillOptions {
                opacity: Some(0.5),
                ..Default::default()
            },
        );
        assert_eq!(n, 4);
        assert_eq!(px(&g, 1, 1)[3], 64);
    }

    #[test]
    fn mask_skips_outside() {
        let mut g = TileGrid::new(10, 10).unwrap();
        let mut m = SelectionMask::new(10, 10);
        m.select_rect(4.0, 4.0, 3.0, 3.0);
        let n = fill_plane(
            &mut g,
            FillRect {
                x: 0.0,
                y: 0.0,
                w: 10.0,
                h: 10.0,
            },
            FillColor {
                r: 255.0,
                g: 0.0,
                b: 0.0,
                a: 255.0,
            },
            FillOptions {
                mask: Some(&m),
                ..Default::default()
            },
        );
        assert_eq!(n, 9);
        assert_eq!(px(&g, 5, 5), [255, 0, 0, 255]);
        assert_eq!(px(&g, 0, 0), [0, 0, 0, 0]);
    }

    #[test]
    fn clipped_to_document() {
        let mut g = TileGrid::new(6, 6).unwrap();
        let n = fill_plane(
            &mut g,
            FillRect {
                x: -4.0,
                y: -4.0,
                w: 8.0,
                h: 8.0,
            },
            FillColor {
                r: 1.0,
                g: 2.0,
                b: 3.0,
                a: 255.0,
            },
            FillOptions::default(),
        );
        assert_eq!(n, 16);
        assert_eq!(px(&g, 0, 0), [1, 2, 3, 255]);
        assert_eq!(px(&g, 4, 4), [0, 0, 0, 0]);
    }

    #[test]
    fn off_canvas_or_zero_opacity_is_noop() {
        let mut g = TileGrid::new(6, 6).unwrap();
        assert_eq!(
            fill_plane(
                &mut g,
                FillRect {
                    x: 10.0,
                    y: 10.0,
                    w: 4.0,
                    h: 4.0
                },
                FillColor {
                    r: 9.0,
                    g: 9.0,
                    b: 9.0,
                    a: 255.0
                },
                FillOptions::default()
            ),
            0
        );
        assert_eq!(
            fill_plane(
                &mut g,
                FillRect {
                    x: 0.0,
                    y: 0.0,
                    w: 6.0,
                    h: 6.0
                },
                FillColor {
                    r: 9.0,
                    g: 9.0,
                    b: 9.0,
                    a: 255.0
                },
                FillOptions {
                    opacity: Some(0.0),
                    ..Default::default()
                }
            ),
            0
        );
        assert_eq!(g.allocated(), 0);
    }
}
