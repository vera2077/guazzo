//! Document metadata helpers: print units, resolutions and preset shapes.
//!
//! Pure arithmetic and byte-header sniffing; no DOM and no storage.

use serde::{Deserialize, Serialize};

pub const MAX_DIM: f64 = 16384.0;
pub const MAX_IMPORT_BYTES: usize = 256 * 1024 * 1024;
pub const MAX_JSON_TOKENS: usize = 4_000_000;
pub const MAX_JSON_BYTES: usize = 192 * 1024 * 1024;
pub const MAX_PIXELS: f64 = 64.0 * 1024.0 * 1024.0;

fn u16be(head: &[u8], at: usize) -> Option<u16> {
    Some(((*head.get(at)? as u16) << 8) | *head.get(at + 1)? as u16)
}

fn u16le(head: &[u8], at: usize) -> Option<u16> {
    Some(*head.get(at)? as u16 | ((*head.get(at + 1)? as u16) << 8))
}

fn u32be(head: &[u8], at: usize) -> Option<u32> {
    Some(
        ((*head.get(at)? as u32) << 24)
            | ((*head.get(at + 1)? as u32) << 16)
            | ((*head.get(at + 2)? as u32) << 8)
            | *head.get(at + 3)? as u32,
    )
}

fn i32le(head: &[u8], at: usize) -> Option<i32> {
    let v = *head.get(at)? as u32
        | ((*head.get(at + 1)? as u32) << 8)
        | ((*head.get(at + 2)? as u32) << 16)
        | ((*head.get(at + 3)? as u32) << 24);
    Some(v as i32)
}

fn u24le(head: &[u8], at: usize) -> Option<u32> {
    Some(
        *head.get(at)? as u32
            | ((*head.get(at + 1)? as u32) << 8)
            | ((*head.get(at + 2)? as u32) << 16),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageSize {
    pub width: u32,
    pub height: u32,
}

/// The pixel size a raster header declares, or `None`.
pub fn sniff_image_size(head: &[u8]) -> Option<ImageSize> {
    // PNG signature, IHDR width/height at 16 and 20.
    if head.len() >= 24 && head[0] == 0x89 && head[1] == 0x50 && head[2] == 0x4e && head[3] == 0x47
    {
        return Some(ImageSize {
            width: u32be(head, 16)?,
            height: u32be(head, 20)?,
        });
    }
    // GIF87a / GIF89a little-endian screen descriptor.
    if head.len() >= 10 && head[0] == 0x47 && head[1] == 0x49 && head[2] == 0x46 {
        return Some(ImageSize {
            width: u16le(head, 6)? as u32,
            height: u16le(head, 8)? as u32,
        });
    }
    // BMP: "BM", DIB header size at 14; CORE (12) uses u16, the rest i32.
    if head.len() >= 26 && head[0] == 0x42 && head[1] == 0x4d {
        let dib = u32be(head, 14)?;
        if dib == 12 {
            return Some(ImageSize {
                width: u16le(head, 18)? as u32,
                height: u16le(head, 20)? as u32,
            });
        }
        return Some(ImageSize {
            width: i32le(head, 18)?.unsigned_abs(),
            height: i32le(head, 22)?.unsigned_abs(),
        });
    }
    // WebP: RIFF....WEBP, then VP8X / VP8 / VP8L.
    if head.len() >= 30
        && head[0] == 0x52
        && head[1] == 0x49
        && head[2] == 0x46
        && head[3] == 0x46
        && head[8] == 0x57
        && head[9] == 0x45
        && head[10] == 0x42
        && head[11] == 0x50
    {
        let chunk = &head[12..16];
        if chunk == b"VP8X" {
            return Some(ImageSize {
                width: u24le(head, 24)? + 1,
                height: u24le(head, 27)? + 1,
            });
        }
        if chunk == b"VP8 " {
            return Some(ImageSize {
                width: (u16le(head, 26)? & 0x3fff) as u32,
                height: (u16le(head, 28)? & 0x3fff) as u32,
            });
        }
        if chunk == b"VP8L" && head.len() >= 25 {
            let b0 = head[21] as u32;
            let b1 = head[22] as u32;
            let b2 = head[23] as u32;
            let b3 = head[24] as u32;
            return Some(ImageSize {
                width: (((b1 & 0x3f) << 8) | b0) + 1,
                height: (((b3 & 0x0f) << 10) | (b2 << 2) | ((b1 & 0xc0) >> 6)) + 1,
            });
        }
    }
    // JPEG: walk the segment chain to the first Start Of Frame.
    if head.len() >= 4 && head[0] == 0xff && head[1] == 0xd8 {
        let mut at = 2usize;
        while at + 9 <= head.len() {
            if head[at] != 0xff {
                at += 1;
                continue;
            }
            let marker = head[at + 1];
            at += 2;
            if marker == 0xff {
                at -= 1;
                continue;
            }
            if marker == 0xd8 || marker == 0x01 || (0xd0..=0xd7).contains(&marker) {
                continue;
            }
            if marker == 0xd9 || marker == 0xda {
                break;
            }
            let len = u16be(head, at)? as usize;
            if len < 2 {
                break;
            }
            let is_sof = (0xc0..=0xc3).contains(&marker)
                || (0xc5..=0xc7).contains(&marker)
                || (0xc9..=0xcb).contains(&marker)
                || (0xcd..=0xcf).contains(&marker);
            if is_sof && at + 7 <= head.len() {
                return Some(ImageSize {
                    width: u16be(head, at + 5)? as u32,
                    height: u16be(head, at + 3)? as u32,
                });
            }
            at += len;
        }
    }
    None
}

pub fn image_import_refusal(width: f64, height: f64) -> Option<String> {
    if !width.is_finite() || !height.is_finite() || width < 1.0 || height < 1.0 {
        return Some("That file does not contain a picture with a usable size.".into());
    }
    if width > MAX_DIM || height > MAX_DIM {
        return Some(format!(
            "Pictures can be up to {} px per side. This one is {} x {}.",
            MAX_DIM as u32,
            width.round() as i64,
            height.round() as i64
        ));
    }
    if width * height > MAX_PIXELS {
        let mp = ((width * height) / 1e6).round() as i64;
        return Some(format!(
            "Pictures can be up to {} megapixels. This one is {}.",
            (MAX_PIXELS / 1e6) as i64,
            mp
        ));
    }
    None
}

/// Refusal for a project JSON text holding an implausible number of containers.
pub fn json_shape_refusal(text: &str) -> Option<String> {
    if text.len() <= MAX_JSON_BYTES {
        let mut tokens = 0usize;
        for b in text.bytes() {
            if b == b'[' || b == b'{' {
                tokens += 1;
                if tokens > MAX_JSON_TOKENS {
                    return Some(format!(
                        "That project has more than {} arrays or objects, which is not a document Guazzo wrote.",
                        thousands(MAX_JSON_TOKENS)
                    ));
                }
            }
        }
    }
    None
}

pub fn json_import_refusal(bytes: usize) -> Option<String> {
    if bytes <= MAX_JSON_BYTES {
        return None;
    }
    Some(format!(
        "Project files can be up to {} MB. This one is {} MB.",
        MAX_JSON_BYTES / (1024 * 1024),
        (bytes as f64 / (1024.0 * 1024.0)).round() as i64
    ))
}

/// `4,000,000` like JS `toLocaleString("en-US")`.
fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DocUnit {
    Px,
    In,
    Cm,
    Mm,
    Pt,
    Pica,
}

impl DocUnit {
    pub fn label(self) -> &'static str {
        match self {
            DocUnit::Px => "Pixels",
            DocUnit::In => "Inches",
            DocUnit::Cm => "Centimeters",
            DocUnit::Mm => "Millimeters",
            DocUnit::Pt => "Points",
            DocUnit::Pica => "Picas",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "px" => Some(DocUnit::Px),
            "in" => Some(DocUnit::In),
            "cm" => Some(DocUnit::Cm),
            "mm" => Some(DocUnit::Mm),
            "pt" => Some(DocUnit::Pt),
            "pica" => Some(DocUnit::Pica),
            _ => None,
        }
    }
}

pub const UNIT_ORDER: [DocUnit; 6] = [
    DocUnit::Px,
    DocUnit::In,
    DocUnit::Cm,
    DocUnit::Mm,
    DocUnit::Pt,
    DocUnit::Pica,
];

pub fn unit_to_px(value: f64, unit: DocUnit, dpi: f64) -> f64 {
    match unit {
        DocUnit::Px => value,
        DocUnit::In => value * dpi,
        DocUnit::Cm => (value * dpi) / 2.54,
        DocUnit::Mm => (value * dpi) / 25.4,
        DocUnit::Pt => (value * dpi) / 72.0,
        DocUnit::Pica => (value * dpi) / 6.0,
    }
}

pub fn px_to_unit(value: f64, unit: DocUnit, dpi: f64) -> f64 {
    let per = unit_to_px(1.0, unit, dpi);
    if per == 0.0 {
        value
    } else {
        value / per
    }
}

pub fn dimensions_to_pixels(
    width: f64,
    height: f64,
    unit: DocUnit,
    dpi: f64,
    limit: f64,
) -> [i64; 2] {
    let w = unit_to_px(width, unit, dpi).round();
    let h = unit_to_px(height, unit, dpi).round();
    let clamp = |v: f64| -> i64 {
        if v.is_finite() {
            limit.min(v.max(1.0)) as i64
        } else {
            1
        }
    };
    [clamp(w), clamp(h)]
}

pub fn image_size_mb(width: f64, height: f64) -> String {
    let mb = (width * height * 4.0) / (1024.0 * 1024.0);
    if mb < 10.0 {
        format!("{mb:.1} MB")
    } else {
        format!("{} MB", mb.round() as i64)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DocPreset {
    pub name: String,
    pub w: f64,
    pub h: f64,
    pub unit: DocUnit,
    pub dpi: f64,
}

pub fn builtin_presets() -> Vec<DocPreset> {
    let p = |name: &str, w, h, unit, dpi| DocPreset {
        name: name.into(),
        w,
        h,
        unit,
        dpi,
    };
    vec![
        p("Default Photoshop Size", 7.0, 5.0, DocUnit::In, 300.0),
        p("Landscape, 13 × 19", 19.0, 13.0, DocUnit::In, 300.0),
        p("Portrait, 13 × 19", 13.0, 19.0, DocUnit::In, 300.0),
        p("U.S. Paper, 8.5 × 11", 8.5, 11.0, DocUnit::In, 300.0),
        p("A4, 210 × 297 mm", 210.0, 297.0, DocUnit::Mm, 300.0),
        p("Web, 1920 × 1080", 1920.0, 1080.0, DocUnit::Px, 72.0),
        p("Web, 1280 × 720", 1280.0, 720.0, DocUnit::Px, 72.0),
        p("Square, 2048 × 2048", 2048.0, 2048.0, DocUnit::Px, 72.0),
    ]
}

/// Accepts a JSON-ish list and keeps only usable presets; the JS original takes
/// `unknown` from localStorage. Strings and non-objects are dropped.
pub fn sanitise_presets(input: &[serde_json::Value], max: usize) -> Vec<DocPreset> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for raw in input {
        let Some(obj) = raw.as_object() else { continue };
        let Some(name) = obj.get("name").and_then(|v| v.as_str()) else {
            continue;
        };
        let name = name.trim();
        if name.is_empty() {
            continue;
        }
        let Some(w) = obj.get("w").and_then(|v| v.as_f64()) else {
            continue;
        };
        let Some(h) = obj.get("h").and_then(|v| v.as_f64()) else {
            continue;
        };
        let Some(dpi) = obj.get("dpi").and_then(|v| v.as_f64()) else {
            continue;
        };
        let Some(unit) = obj
            .get("unit")
            .and_then(|v| v.as_str())
            .and_then(DocUnit::parse)
        else {
            continue;
        };
        if !(w > 0.0 && h > 0.0 && dpi > 0.0) {
            continue;
        }
        let mut name = name.chars().take(60).collect::<String>();
        name = name.trim_end().to_string();
        if !seen.insert(name.clone()) {
            continue;
        }
        out.push(DocPreset {
            name,
            w,
            h,
            unit,
            dpi: dpi.round(),
        });
        if out.len() >= max {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64, tol: f64) {
        assert!((a - b).abs() <= tol, "{a} != {b}");
    }

    #[test]
    fn unit_conversion_covers_print_units() {
        assert_eq!(unit_to_px(1.0, DocUnit::Px, 300.0), 1.0);
        assert_eq!(unit_to_px(1.0, DocUnit::In, 300.0), 300.0);
        close(unit_to_px(1.0, DocUnit::Cm, 300.0), 300.0 / 2.54, 1e-9);
        close(unit_to_px(1.0, DocUnit::Mm, 300.0), 300.0 / 25.4, 1e-9);
        close(unit_to_px(1.0, DocUnit::Pt, 300.0), 300.0 / 72.0, 1e-9);
        assert_eq!(unit_to_px(1.0, DocUnit::Pica, 300.0), 50.0);
    }

    #[test]
    fn px_to_unit_is_inverse() {
        for unit in UNIT_ORDER {
            let px = unit_to_px(3.5, unit, 240.0);
            close(px_to_unit(px, unit, 240.0), 3.5, 1e-9);
        }
        assert_eq!(px_to_unit(42.0, DocUnit::In, 0.0), 42.0);
    }

    #[test]
    fn dimensions_clamp_and_never_return_zero() {
        assert_eq!(
            dimensions_to_pixels(19.0, 13.0, DocUnit::In, 300.0, MAX_DIM),
            [5700, 3900]
        );
        assert_eq!(
            dimensions_to_pixels(500.0, 0.0, DocUnit::In, 300.0, MAX_DIM),
            [MAX_DIM as i64, 1]
        );
        assert_eq!(
            dimensions_to_pixels(-5.0, f64::NAN, DocUnit::Px, 300.0, MAX_DIM),
            [1, 1]
        );
    }

    #[test]
    fn size_strings_match_the_original() {
        assert_eq!(image_size_mb(1000.0, 1000.0), "3.8 MB");
        assert_eq!(image_size_mb(2048.0, 2048.0), "16 MB");
    }

    #[test]
    fn a4_preset_converts() {
        let a4 = builtin_presets()
            .into_iter()
            .find(|p| p.name.starts_with("A4"))
            .unwrap();
        let [w, h] = dimensions_to_pixels(a4.w, a4.h, a4.unit, a4.dpi, MAX_DIM);
        assert_eq!(w, ((210.0f64 * 300.0) / 25.4).round() as i64);
        assert_eq!(h, ((297.0f64 * 300.0) / 25.4).round() as i64);
    }

    #[test]
    fn default_preset_is_small() {
        let first = &builtin_presets()[0];
        let [w, h] = dimensions_to_pixels(first.w, first.h, first.unit, first.dpi, MAX_DIM);
        assert!(w * h <= 4_000_000);
    }

    #[test]
    fn presets_drop_malformed_and_duplicate_entries() {
        let input = serde_json::json!([
            {"name":"Good","w":8,"h":6,"unit":"in","dpi":300},
            {"name":"Good","w":8,"h":6,"unit":"in","dpi":300},
            {"name":"","w":8,"h":6,"unit":"in","dpi":300},
            {"name":"Zero","w":0,"h":6,"unit":"in","dpi":300},
            {"name":"BadUnit","w":8,"h":6,"unit":"furlong","dpi":300},
            {"name":"NoDpi","w":8,"h":6,"unit":"in","dpi":0},
            null,
            "nope"
        ]);
        let out = sanitise_presets(input.as_array().unwrap(), 40);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].name, "Good");
    }

    #[test]
    fn presets_respect_the_cap() {
        let many: Vec<_> = (0..100)
            .map(|i| serde_json::json!({"name":format!("P{i}"),"w":1,"h":1,"unit":"px","dpi":72}))
            .collect();
        assert_eq!(sanitise_presets(&many, 40).len(), 40);
        assert_eq!(sanitise_presets(&[], 40).len(), 0);
    }

    #[test]
    fn json_size_refusal_names_the_limit() {
        assert!(json_import_refusal(MAX_JSON_BYTES).is_none());
        let refusal = json_import_refusal(MAX_JSON_BYTES + 1024 * 1024).unwrap();
        assert!(refusal.contains("192 MB"));
    }

    #[test]
    fn picture_refusals_are_specific() {
        assert!(image_import_refusal(8000.0, 6000.0).is_none());
        let wide = image_import_refusal(20000.0, 400.0).unwrap();
        assert!(wide.contains("up to 16384 px per side"));
        assert!(wide.contains("20000 x 400"));
        let big = image_import_refusal(10000.0, 10000.0).unwrap();
        assert!(big.contains("megapixels"));
        assert!(image_import_refusal(0.0, 10.0)
            .unwrap()
            .contains("usable size"));
        assert!(json_shape_refusal(&"[{".repeat(2_000_001)).is_some());
    }

    #[test]
    fn sniffs_png_and_gif_headers() {
        let mut png = vec![0u8; 24];
        png[..4].copy_from_slice(&[0x89, 0x50, 0x4e, 0x47]);
        png[16..20].copy_from_slice(&640u32.to_be_bytes());
        png[20..24].copy_from_slice(&480u32.to_be_bytes());
        assert_eq!(
            sniff_image_size(&png),
            Some(ImageSize {
                width: 640,
                height: 480
            })
        );
        let mut gif = vec![0u8; 10];
        gif[..3].copy_from_slice(b"GIF");
        gif[6..8].copy_from_slice(&32u16.to_le_bytes());
        gif[8..10].copy_from_slice(&16u16.to_le_bytes());
        assert_eq!(
            sniff_image_size(&gif),
            Some(ImageSize {
                width: 32,
                height: 16
            })
        );
        assert_eq!(sniff_image_size(&[0, 1, 2]), None);
    }
}
