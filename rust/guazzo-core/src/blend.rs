//! Byte-facing wrappers around the verified `blend-rs` port.

pub use blend_rs::port::{clamp01, composite_pixel_f64};

/// Composite one straight-alpha RGBA byte pixel.
pub fn composite_pixel(mode: &str, src: [u8; 4], dst: [u8; 4], x: f64, y: f64) -> [u8; 4] {
    let src = src.map(f64::from);
    let dst = dst.map(f64::from);
    let mut out = [0u8; 4];
    blend_rs::port::composite_pixel(mode, src, dst, &mut out, x, y);
    out
}

/// Convenience for tests and callers: composite and return the RGBA byte pixel.
pub fn blend_pixel(mode: &str, src: [u8; 4], dst: [u8; 4], x: f64, y: f64) -> [u8; 4] {
    composite_pixel(mode, src, dst, x, y)
}
