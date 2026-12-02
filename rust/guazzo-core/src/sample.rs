//! The one bilinear sampler: port of `src/engine/sample.ts`.
//!
//! RGB is accumulated PREMULTIPLIED by alpha, so a transparent neighbour
//! contributes nothing instead of pulling the colour toward black.

use crate::tile::TileGrid;

#[derive(Debug, Default, Clone, Copy)]
pub struct PremulSample {
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
    pub wsum: f64,
}

pub fn empty_sample() -> PremulSample {
    PremulSample::default()
}

/// Bilinear sample of straight RGBA bytes at buffer coordinates where texel
/// `(i,j)` is centred on `(i,j)`. `clamp=false` treats outside as transparent.
pub fn sample_premul(
    src: &[u8],
    w: usize,
    h: usize,
    x: f64,
    y: f64,
    out: &mut PremulSample,
    clamp: bool,
) {
    *out = PremulSample::default();
    if w == 0 || h == 0 {
        return;
    }
    let x0 = x.floor();
    let y0 = y.floor();
    let fx = x - x0;
    let fy = y - y0;
    for dy in 0..=1 {
        for dx in 0..=1 {
            let wt = (if dx == 1 { fx } else { 1.0 - fx }) * (if dy == 1 { fy } else { 1.0 - fy });
            if wt <= 0.0 {
                continue;
            }
            let mut sx = x0 as i64 + dx;
            let mut sy = y0 as i64 + dy;
            if clamp {
                sx = sx.clamp(0, w as i64 - 1);
                sy = sy.clamp(0, h as i64 - 1);
            } else if sx < 0 || sy < 0 || sx >= w as i64 || sy >= h as i64 {
                continue;
            }
            let i = (sy as usize * w + sx as usize) * 4;
            let sa = src.get(i + 3).copied().unwrap_or(0) as f64 / 255.0;
            out.r += src.get(i).copied().unwrap_or(0) as f64 * sa * wt;
            out.g += src.get(i + 1).copied().unwrap_or(0) as f64 * sa * wt;
            out.b += src.get(i + 2).copied().unwrap_or(0) as f64 * sa * wt;
            out.a += sa * wt;
            out.wsum += wt;
        }
    }
}

/// Straight colour of a sample, or zero when nothing was hit.
pub fn straight_rgb(s: &PremulSample) -> [f64; 3] {
    if s.a > 0.0 {
        [s.r / s.a, s.g / s.a, s.b / s.a]
    } else {
        [0.0, 0.0, 0.0]
    }
}

/// Read a whole grid into a straight-RGBA byte buffer of `w*h*4`.
pub fn read_grid_rgba(grid: &TileGrid, w: i64, h: i64) -> Result<Vec<u8>, String> {
    let mut buf = vec![0u8; (w * h * 4) as usize];
    grid.read_rect(0, 0, w, h, &mut buf)?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn red_then_clear() -> Vec<u8> {
        let mut b = vec![0u8; 2 * 4];
        b[0] = 255;
        b[3] = 255;
        b
    }

    #[test]
    fn flat_opaque_field_samples_exactly() {
        let (w, h) = (4usize, 4usize);
        let mut buf = vec![0u8; w * h * 4];
        for i in 0..w * h {
            buf[i * 4] = 10;
            buf[i * 4 + 1] = 120;
            buf[i * 4 + 2] = 200;
            buf[i * 4 + 3] = 255;
        }
        let mut s = empty_sample();
        for &(x, y) in &[(0.0, 0.0), (1.5, 2.25), (3.0, 3.0)] {
            sample_premul(&buf, w, h, x, y, &mut s, true);
            let rgb = straight_rgb(&s);
            assert_eq!(rgb[0].round(), 10.0);
            assert_eq!(rgb[1].round(), 120.0);
            assert_eq!(rgb[2].round(), 200.0);
            assert_eq!((s.a * 255.0).round(), 255.0);
        }
    }

    #[test]
    fn transparent_neighbour_does_not_darken() {
        let mut s = empty_sample();
        sample_premul(&red_then_clear(), 2, 1, 0.5, 0.0, &mut s, true);
        let rgb = straight_rgb(&s);
        assert_eq!(rgb[0].round(), 255.0);
        assert_eq!(rgb[1].round(), 0.0);
        assert_eq!((s.a * 255.0).round(), 128.0);
    }

    #[test]
    fn clamp_extends_edge() {
        let mut s = empty_sample();
        sample_premul(&red_then_clear(), 2, 1, -6.0, 0.0, &mut s, true);
        let rgb = straight_rgb(&s);
        assert_eq!(rgb[0].round(), 255.0);
        assert_eq!((s.a * 255.0).round(), 255.0);
    }

    #[test]
    fn no_clamp_reports_partial_footprint() {
        let mut s = empty_sample();
        sample_premul(&red_then_clear(), 2, 1, 9.0, 0.0, &mut s, false);
        assert_eq!(s.a, 0.0);
        assert_eq!(s.wsum, 0.0);
        sample_premul(&red_then_clear(), 2, 1, 1.5, 0.0, &mut s, false);
        assert!(s.wsum > 0.0 && s.wsum < 1.0);
    }

    #[test]
    fn read_grid_copies_transparency() {
        let mut g = TileGrid::new(4, 4).unwrap();
        g.write_rect(
            1,
            1,
            2,
            2,
            &[
                255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255,
            ],
        )
        .unwrap();
        let buf = read_grid_rgba(&g, 4, 4).unwrap();
        assert_eq!(buf.len(), 64);
        assert_eq!(buf[20], 255);
        assert_eq!(buf[3], 0);
    }
}
