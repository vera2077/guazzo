//! Fill a rect with a two-stop gradient (Gradient tool). Port of
//! `src/engine/gradient.ts`.

use crate::blend::{clamp01, composite_pixel_f64};
use crate::jsmath::to_u8_clamped;
use crate::mask::PixelMask;
use crate::tile::TileGrid;
use crate::TILE;

#[derive(Debug, Clone, Copy, Default)]
pub struct GradColor {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

#[derive(Debug, Clone, Copy)]
pub struct GradientStop {
    pub x: f64,
    pub y: f64,
    pub c: GradColor,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GradientKind {
    Linear,
    Radial,
}

#[derive(Debug, Clone, Copy)]
pub struct GradientSpec {
    pub kind: GradientKind,
    pub from: GradientStop,
    pub to: GradientStop,
}

/// Linear: t is the projection onto from→to, clamped. Radial: distance/radius.
pub fn fill_gradient(
    grid: &mut TileGrid,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    spec: &GradientSpec,
    mask: Option<&dyn PixelMask>,
) {
    let x0 = 0f64.max(x.floor());
    let y0 = 0f64.max(y.floor());
    let x1 = (grid.width() as f64).min((x + w).ceil());
    let y1 = (grid.height() as f64).min((y + h).ceil());
    if x1 <= x0 || y1 <= y0 {
        return;
    }
    let dx = spec.to.x - spec.from.x;
    let dy = spec.to.y - spec.from.y;
    let denom = dx * dx + dy * dy;
    let rlen = denom.sqrt().max(0.5);
    let f = spec.from.c;
    let t = spec.to.c;
    grid.for_each_tile_in_rect(
        x0 as i64,
        y0 as i64,
        (x1 - x0) as i64,
        (y1 - y0) as i64,
        true,
        |tile, r| {
            for yy in 0..r.ch {
                let py = (r.by + r.cy as i64 + yy as i64) as f64 + 0.5;
                let mut p = ((r.cy + yy) * TILE + r.cx) * 4;
                for xx in 0..r.cw {
                    let px = (r.bx + r.cx as i64 + xx as i64) as f64 + 0.5;
                    let u = if spec.kind == GradientKind::Linear {
                        if denom == 0.0 {
                            0.0
                        } else {
                            clamp01(((px - spec.from.x) * dx + (py - spec.from.y) * dy) / denom)
                                .unwrap_or(0.0)
                        }
                    } else {
                        let ddx = px - spec.from.x;
                        let ddy = py - spec.from.y;
                        clamp01((ddx * ddx + ddy * ddy).sqrt() / rlen).unwrap_or(0.0)
                    };
                    let sr = f.r + (t.r - f.r) * u;
                    let sg = f.g + (t.g - f.g) * u;
                    let sb = f.b + (t.b - f.b) * u;
                    let mut sa = f.a + (t.a - f.a) * u;
                    if let Some(m) = mask {
                        let ma = m.alpha_at(px as i64, py as i64);
                        if ma == 0 {
                            p += 4;
                            continue;
                        }
                        sa = sa * ma as f64 / 255.0;
                    }
                    let dst = [
                        tile.data[p] as f64,
                        tile.data[p + 1] as f64,
                        tile.data[p + 2] as f64,
                        tile.data[p + 3] as f64,
                    ];
                    let mut out = [0f64; 4];
                    composite_pixel_f64("normal", [sr, sg, sb, sa], dst, &mut out, px, py);
                    tile.data[p] = to_u8_clamped(out[0]);
                    tile.data[p + 1] = to_u8_clamped(out[1]);
                    tile.data[p + 2] = to_u8_clamped(out[2]);
                    tile.data[p + 3] = to_u8_clamped(out[3]);
                    p += 4;
                }
            }
            tile.version = tile.version.wrapping_add(1);
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn px(g: &TileGrid, x: i64, y: i64) -> [u8; 4] {
        let mut out = [0u8; 4];
        g.read_rect(x, y, 1, 1, &mut out).unwrap();
        out
    }

    fn spec(kind: GradientKind, from: GradientStop, to: GradientStop) -> GradientSpec {
        GradientSpec { kind, from, to }
    }

    const RED: GradColor = GradColor {
        r: 255.0,
        g: 0.0,
        b: 0.0,
        a: 255.0,
    };
    const BLUE: GradColor = GradColor {
        r: 0.0,
        g: 0.0,
        b: 255.0,
        a: 255.0,
    };

    #[test]
    fn linear_lands_on_exact_colours() {
        let mut g = TileGrid::new(4, 2).unwrap();
        fill_gradient(
            &mut g,
            0.0,
            0.0,
            4.0,
            2.0,
            &spec(
                GradientKind::Linear,
                GradientStop {
                    x: 0.0,
                    y: 0.0,
                    c: RED,
                },
                GradientStop {
                    x: 4.0,
                    y: 0.0,
                    c: BLUE,
                },
            ),
            None,
        );
        assert_eq!(px(&g, 0, 0), [223, 0, 32, 255]);
        assert_eq!(px(&g, 1, 0), [159, 0, 96, 255]);
        assert_eq!(px(&g, 2, 1), [96, 0, 159, 255]);
        assert_eq!(px(&g, 3, 1), [32, 0, 223, 255]);
    }

    #[test]
    fn transparent_end_composites() {
        let mut g = TileGrid::new(4, 1).unwrap();
        fill_gradient(
            &mut g,
            0.0,
            0.0,
            4.0,
            1.0,
            &spec(
                GradientKind::Linear,
                GradientStop {
                    x: 0.0,
                    y: 0.0,
                    c: RED,
                },
                GradientStop {
                    x: 4.0,
                    y: 0.0,
                    c: GradColor { a: 0.0, ..RED },
                },
            ),
            None,
        );
        assert_eq!(px(&g, 2, 0), [255, 0, 0, 96]);
        let p = px(&g, 3, 0);
        assert_eq!(&p[..3], &[255, 0, 0]);
        assert!(p[3] > 0 && p[3] < 64);
    }

    #[test]
    fn radial_centre_and_beyond() {
        let mut g = TileGrid::new(10, 5).unwrap();
        fill_gradient(
            &mut g,
            0.0,
            0.0,
            10.0,
            5.0,
            &spec(
                GradientKind::Radial,
                GradientStop {
                    x: 2.0,
                    y: 2.0,
                    c: RED,
                },
                GradientStop {
                    x: 6.0,
                    y: 2.0,
                    c: BLUE,
                },
            ),
            None,
        );
        assert_eq!(px(&g, 2, 2), [210, 0, 45, 255]);
        assert_eq!(px(&g, 8, 2), [0, 0, 255, 255]);
    }

    #[test]
    fn fill_respects_rect() {
        let mut g = TileGrid::new(4, 1).unwrap();
        fill_gradient(
            &mut g,
            0.0,
            0.0,
            2.0,
            1.0,
            &spec(
                GradientKind::Linear,
                GradientStop {
                    x: 0.0,
                    y: 0.0,
                    c: RED,
                },
                GradientStop {
                    x: 4.0,
                    y: 0.0,
                    c: BLUE,
                },
            ),
            None,
        );
        assert_eq!(g.allocated(), 1);
        assert_eq!(px(&g, 1, 0)[3], 255);
        assert_eq!(px(&g, 2, 0), [0, 0, 0, 0]);
        assert_eq!(px(&g, 3, 0), [0, 0, 0, 0]);
    }

    #[test]
    fn degenerate_renders_from_colour() {
        let mut g = TileGrid::new(2, 1).unwrap();
        fill_gradient(
            &mut g,
            0.0,
            0.0,
            2.0,
            1.0,
            &spec(
                GradientKind::Linear,
                GradientStop {
                    x: 1.0,
                    y: 0.0,
                    c: RED,
                },
                GradientStop {
                    x: 1.0,
                    y: 0.0,
                    c: BLUE,
                },
            ),
            None,
        );
        assert_eq!(px(&g, 0, 0), [255, 0, 0, 255]);
        assert_eq!(px(&g, 1, 0), [255, 0, 0, 255]);
    }
}
