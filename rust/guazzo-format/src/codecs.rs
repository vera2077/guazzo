//! Raster codecs: PNG, JPEG, WebP, GIF, BMP.
//!
//! Decoding is delegated to `image`; dimension and pixel limits are checked
//! before the bitmap is allocated. TIFF deliberately stays in `guazzo-core`
//! because Guazzo's reader is narrower and fixes a CMYK/YCbCr mis-decode.

use std::io::Cursor;

use guazzo_core::docmeta::{MAX_DIM, MAX_PIXELS};
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::{CompressionType, FilterType, PngEncoder};
use image::codecs::webp::WebPEncoder;
use image::imageops::FilterType as ResizeFilter;
use image::{ImageEncoder, ImageFormat as CrateFormat, ImageReader};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
    Webp,
    Gif,
    Bmp,
}

impl ImageFormat {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpg",
            Self::Webp => "webp",
            Self::Gif => "gif",
            Self::Bmp => "bmp",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

pub fn sniff_format(bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        return Some(ImageFormat::Png);
    }
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        return Some(ImageFormat::Jpeg);
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(ImageFormat::Webp);
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some(ImageFormat::Gif);
    }
    if bytes.starts_with(b"BM") {
        return Some(ImageFormat::Bmp);
    }
    None
}

fn check_dimensions(width: u32, height: u32) -> Result<(), String> {
    if width == 0 || height == 0 {
        return Err("image: the file has no pixels".into());
    }
    if width as f64 > MAX_DIM || height as f64 > MAX_DIM {
        return Err(format!(
            "image: document is too large ({width} × {height} exceeds the {}px canvas limit)",
            MAX_DIM as u32
        ));
    }
    if width as f64 * height as f64 > MAX_PIXELS {
        return Err(format!(
            "image: document is too large ({width} × {height} = {:.1} MP exceeds the {} MP pixel limit)",
            width as f64 * height as f64 / 1e6,
            MAX_PIXELS / 1e6
        ));
    }
    Ok(())
}

/// Decode any supported raster format to straight-alpha RGBA8.
pub fn decode_image(bytes: &[u8]) -> Result<DecodedImage, String> {
    if bytes.is_empty() {
        return Err("image: the file is empty".into());
    }
    let probe = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| format!("image: could not read the file ({e})"))?;
    let (width, height) = probe
        .into_dimensions()
        .map_err(|e| format!("image: could not read the dimensions ({e})"))?;
    check_dimensions(width, height)?;
    let img = image::load_from_memory(bytes)
        .map_err(|e| format!("image: could not decode the file ({e})"))?;
    let rgba = img.to_rgba8();
    check_dimensions(rgba.width(), rgba.height())?;
    Ok(DecodedImage {
        width: rgba.width(),
        height: rgba.height(),
        rgba: rgba.into_raw(),
    })
}

/// Bilinear resize of straight-alpha RGBA before encoding. Canvas exports scale
/// with `imageSmoothingQuality = "high"`; `Lanczos3` is the closest match.
pub fn resize_rgba(
    rgba: &[u8],
    width: u32,
    height: u32,
    new_w: u32,
    new_h: u32,
) -> Result<DecodedImage, String> {
    let buf = image::RgbaImage::from_raw(width, height, rgba.to_vec())
        .ok_or_else(|| "image: the pixel buffer does not match its dimensions".to_string())?;
    let scaled = image::imageops::resize(&buf, new_w, new_h, ResizeFilter::Lanczos3);
    Ok(DecodedImage {
        width: new_w,
        height: new_h,
        rgba: scaled.into_raw(),
    })
}

pub fn encode_png(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    check_dimensions(width, height)?;
    let mut out = Vec::new();
    PngEncoder::new_with_quality(&mut out, CompressionType::Fast, FilterType::Up)
        .write_image(rgba, width, height, image::ExtendedColorType::Rgba8)
        .map_err(|e| format!("png: encode failed ({e})"))?;
    Ok(out)
}

pub fn encode_jpeg(rgba: &[u8], width: u32, height: u32, quality: u8) -> Result<Vec<u8>, String> {
    check_dimensions(width, height)?;
    if rgba.len() != width as usize * height as usize * 4 {
        return Err("jpeg: the pixel buffer does not match its dimensions".into());
    }
    // JPEG has no alpha; flatten onto white exactly like the canvas export path.
    let mut rgb = Vec::with_capacity(width as usize * height as usize * 3);
    for px in rgba.chunks_exact(4) {
        let a = px[3] as u32;
        for &channel in &px[0..3] {
            let over = (channel as u32 * a + 255 * (255 - a) + 127) / 255;
            rgb.push(over as u8);
        }
    }
    let q = quality.clamp(1, 100);
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, q)
        .write_image(&rgb, width, height, image::ExtendedColorType::Rgb8)
        .map_err(|e| format!("jpeg: encode failed ({e})"))?;
    Ok(out)
}

/// `image` can only write lossless WebP. The browser build's canvas export is
/// lossy; that gap is recorded in `research/codecs.md`.
pub fn encode_webp_lossless(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    check_dimensions(width, height)?;
    let mut out = Vec::new();
    WebPEncoder::new_lossless(&mut out)
        .write_image(rgba, width, height, image::ExtendedColorType::Rgba8)
        .map_err(|e| format!("webp: encode failed ({e})"))?;
    Ok(out)
}

#[allow(dead_code)]
fn _crate_format(format: ImageFormat) -> CrateFormat {
    match format {
        ImageFormat::Png => CrateFormat::Png,
        ImageFormat::Jpeg => CrateFormat::Jpeg,
        ImageFormat::Webp => CrateFormat::WebP,
        ImageFormat::Gif => CrateFormat::Gif,
        ImageFormat::Bmp => CrateFormat::Bmp,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(w: u32, h: u32, px: [u8; 4]) -> Vec<u8> {
        px.iter()
            .copied()
            .cycle()
            .take(w as usize * h as usize * 4)
            .collect()
    }

    #[test]
    fn png_roundtrips_exactly() {
        let rgba = solid(7, 5, [10, 20, 30, 200]);
        let png = encode_png(&rgba, 7, 5).unwrap();
        assert_eq!(sniff_format(&png), Some(ImageFormat::Png));
        let decoded = decode_image(&png).unwrap();
        assert_eq!((decoded.width, decoded.height), (7, 5));
        assert_eq!(decoded.rgba, rgba);
    }

    #[test]
    fn jpeg_flattens_and_decodes() {
        let rgba = solid(8, 8, [255, 0, 0, 0]);
        let jpg = encode_jpeg(&rgba, 8, 8, 90).unwrap();
        assert_eq!(sniff_format(&jpg), Some(ImageFormat::Jpeg));
        let decoded = decode_image(&jpg).unwrap();
        assert_eq!((decoded.width, decoded.height), (8, 8));
        let px = &decoded.rgba[0..4];
        assert!(px[0] > 240 && px[1] > 240 && px[2] > 240 && px[3] == 255);
    }

    #[test]
    fn webp_lossless_roundtrips() {
        let rgba = solid(9, 4, [1, 2, 3, 255]);
        let webp = encode_webp_lossless(&rgba, 9, 4).unwrap();
        assert_eq!(sniff_format(&webp), Some(ImageFormat::Webp));
        assert_eq!(decode_image(&webp).unwrap().rgba, rgba);
    }

    #[test]
    fn oversized_dimensions_are_refused_before_decode() {
        let mut png_header = vec![0u8; 33];
        png_header[0..8].copy_from_slice(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]);
        png_header[12..16].copy_from_slice(b"IHDR");
        png_header[16..20].copy_from_slice(&20_000u32.to_be_bytes());
        png_header[20..24].copy_from_slice(&20_000u32.to_be_bytes());
        assert!(decode_image(&png_header).is_err());
    }

    #[test]
    fn resize_uses_the_requested_size() {
        let rgba = solid(4, 4, [50, 60, 70, 255]);
        let out = resize_rgba(&rgba, 4, 4, 8, 8).unwrap();
        assert_eq!((out.width, out.height), (8, 8));
        assert_eq!(out.rgba.len(), 8 * 8 * 4);
    }
}
