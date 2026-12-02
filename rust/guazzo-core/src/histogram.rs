//! Histogram of a composited RGBA buffer.
//!
//! Only pixels with alpha > 0 are counted; a mostly hidden layer must not
//! dominate the shape of the composite.

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Histogram {
    pub r: [u32; 256],
    pub g: [u32; 256],
    pub b: [u32; 256],
    pub luma: [u32; 256],
    pub peak: u32,
    pub count: u64,
    pub mean: u32,
    pub clipped_shadows_num: u64,
    pub clipped_highlights_num: u64,
}

/// ITU-R BT.601 luma, rounded once.
pub fn histogram_luma(r: u8, g: u8, b: u8) -> u8 {
    ((r as u32 * 299 + g as u32 * 587 + b as u32 * 114 + 500) / 1000) as u8
}

impl Histogram {
    pub fn clipped_shadows(&self) -> f64 {
        if self.count == 0 {
            0.0
        } else {
            self.clipped_shadows_num as f64 / self.count as f64
        }
    }

    pub fn clipped_highlights(&self) -> f64 {
        if self.count == 0 {
            0.0
        } else {
            self.clipped_highlights_num as f64 / self.count as f64
        }
    }
}

pub fn histogram_of(rgba: &[u8]) -> Histogram {
    let mut h = Histogram {
        r: [0; 256],
        g: [0; 256],
        b: [0; 256],
        luma: [0; 256],
        peak: 0,
        count: 0,
        mean: 0,
        clipped_shadows_num: 0,
        clipped_highlights_num: 0,
    };
    let mut sum: u64 = 0;
    let n = rgba.len() - (rgba.len() % 4);
    for px in rgba[..n].chunks_exact(4) {
        let a = px[3];
        if a == 0 {
            continue;
        }
        h.r[px[0] as usize] += 1;
        h.g[px[1] as usize] += 1;
        h.b[px[2] as usize] += 1;
        let y = histogram_luma(px[0], px[1], px[2]);
        h.luma[y as usize] += 1;
        sum += y as u64;
        if y == 0 {
            h.clipped_shadows_num += 1;
        }
        if y >= 254 {
            h.clipped_highlights_num += 1;
        }
        h.count += 1;
    }
    for i in 0..256 {
        let m = h.r[i].max(h.g[i]).max(h.b[i]).max(h.luma[i]);
        if m > h.peak {
            h.peak = m;
        }
    }
    if h.count > 0 {
        h.mean = ((sum as f64 / h.count as f64).round()) as u32;
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_only_opaque_pixels_and_reports_mean() {
        let mut buf = Vec::new();
        for _ in 0..3 {
            buf.extend_from_slice(&[10, 20, 30, 255]);
        }
        buf.extend_from_slice(&[200, 200, 200, 0]);
        let h = histogram_of(&buf);
        assert_eq!(h.count, 3);
        assert_eq!(h.r[10], 3);
        assert_eq!(h.g[20], 3);
        assert_eq!(h.b[30], 3);
        assert_eq!(h.luma[histogram_luma(10, 20, 30) as usize], 3);
        assert_eq!(h.mean, histogram_luma(10, 20, 30) as u32);
        assert_eq!(h.r[200], 0);
    }

    #[test]
    fn luma_uses_bt601_weights() {
        assert_eq!(histogram_luma(255, 255, 255), 255);
        assert_eq!(histogram_luma(0, 0, 0), 0);
        assert_eq!(histogram_luma(255, 0, 0), 76);
        assert_eq!(histogram_luma(0, 255, 0), 150);
        assert_eq!(histogram_luma(0, 0, 255), 29);
    }

    #[test]
    fn empty_or_transparent_buffer_has_no_peak() {
        let h = histogram_of(&[0, 0, 0, 0, 1, 2, 3, 0]);
        assert_eq!(h.count, 0);
        assert_eq!(h.peak, 0);
        assert_eq!(h.mean, 0);
        assert_eq!(h.clipped_shadows(), 0.0);
        let empty = histogram_of(&[]);
        assert_eq!(empty.count, 0);
    }

    #[test]
    fn clipping_fractions_are_per_counted_pixel() {
        let mut buf = Vec::new();
        for _ in 0..2 {
            buf.extend_from_slice(&[0, 0, 0, 255]);
        }
        for _ in 0..2 {
            buf.extend_from_slice(&[254, 254, 254, 255]);
        }
        let h = histogram_of(&buf);
        assert_eq!(h.clipped_shadows(), 0.5);
        assert_eq!(h.clipped_highlights(), 0.5);
    }
}
