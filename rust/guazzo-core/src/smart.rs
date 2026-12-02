//! Smart objects: a layer that keeps the source image it was made from, so
//! scaling samples the original instead of blurring the pixels on screen.
//! Port of `src/engine/smart.ts`.

use serde_json::Value;

use crate::docmeta::MAX_DIM;
use crate::jsmath::{js_round, to_u8_clamped};
use crate::mask::Rect;
use crate::sample::{empty_sample, sample_premul, straight_rgb};
use crate::tile::TileGrid;
use crate::transform::{grid_bbox, transform_grid, TransformSpec};

#[derive(Debug, Clone)]
pub struct SmartSource {
    pub width: i64,
    pub height: i64,
    /// Straight RGBA, width * height * 4 bytes.
    pub data: Vec<u8>,
}

#[derive(Debug, Clone, Copy)]
pub struct SmartRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Tight bounds of the pixels that actually paint something.
///
/// `grid_bbox` answers "which tiles are allocated", which is tile-aligned and
/// includes transparent padding; a smart source captured from it would be up to
/// 255 px too large in each direction.
pub fn content_bounds(grid: &TileGrid) -> Option<Rect> {
    let bb = grid_bbox(grid)?;
    let mut raw = vec![0u8; (bb.w * bb.h * 4) as usize];
    // The buffer is exactly the bbox size, so this cannot fail.
    if grid.read_rect(bb.x, bb.y, bb.w, bb.h, &mut raw).is_err() {
        return None;
    }
    let w = bb.w as usize;
    let mut min_x = bb.w as usize;
    let mut min_y = bb.h as usize;
    let mut max_x: i64 = -1;
    let mut max_y: i64 = -1;
    for y in 0..bb.h as usize {
        for x in 0..w {
            if raw[(y * w + x) * 4 + 3] == 0 {
                continue;
            }
            min_x = min_x.min(x);
            max_x = max_x.max(x as i64);
            min_y = min_y.min(y);
            max_y = max_y.max(y as i64);
        }
    }
    if max_x < 0 {
        return None;
    }
    Some(Rect {
        x: bb.x + min_x as i64,
        y: bb.y + min_y as i64,
        w: max_x - min_x as i64 + 1,
        h: max_y - min_y as i64 + 1,
    })
}

/// Capture the layer's painted pixels (tight bounds) as the smart source.
pub fn smart_source_from_grid(grid: &TileGrid) -> Option<SmartSource> {
    let bb = content_bounds(grid)?;
    if bb.w < 1 || bb.h < 1 {
        return None;
    }
    let mut data = vec![0u8; (bb.w * bb.h * 4) as usize];
    if grid.read_rect(bb.x, bb.y, bb.w, bb.h, &mut data).is_err() {
        return None;
    }
    Some(SmartSource {
        width: bb.w,
        height: bb.h,
        data,
    })
}

/// Render `source` into `grid` occupying `rect` (doc coords), replacing whatever
/// the grid held. Sampling always reads the source, never the pixels being
/// replaced.
pub fn render_smart_into_grid(grid: &mut TileGrid, source: &SmartSource, rect: SmartRect) {
    if let Some(old) = grid_bbox(grid) {
        grid.fill_rect(old.x, old.y, old.w, old.h, [0, 0, 0, 0]);
    }

    let x0 = js_round(rect.x) as i64;
    let y0 = js_round(rect.y) as i64;
    let w = (js_round(rect.w) as i64).max(1);
    let h = (js_round(rect.h) as i64).max(1);
    let dx0 = x0.max(0);
    let dy0 = y0.max(0);
    let dx1 = (x0 + w).min(grid.width() as i64);
    let dy1 = (y0 + h).min(grid.height() as i64);
    let dw = dx1 - dx0;
    let dh = dy1 - dy0;
    if dw <= 0 || dh <= 0 {
        return;
    }

    let mut out = vec![0u8; (dw * dh * 4) as usize];
    let mut smp = empty_sample();
    for py in 0..dh {
        for px in 0..dw {
            // dest pixel centre -> source pixel index; source pixel (i, j)
            // centre is i + 0.5.
            let fx = ((dx0 + px) as f64 + 0.5 - x0 as f64) / w as f64 * source.width as f64 - 0.5;
            let fy = ((dy0 + py) as f64 + 0.5 - y0 as f64) / h as f64 * source.height as f64 - 0.5;
            sample_premul(
                &source.data,
                source.width as usize,
                source.height as usize,
                fx,
                fy,
                &mut smp,
                false,
            );
            let o = ((py * dw + px) * 4) as usize;
            if smp.a > 0.0 {
                let rgb = straight_rgb(&smp);
                out[o] = to_u8_clamped(rgb[0]);
                out[o + 1] = to_u8_clamped(rgb[1]);
                out[o + 2] = to_u8_clamped(rgb[2]);
            }
            out[o + 3] = to_u8_clamped(smp.a * 255.0);
        }
    }
    // The buffer is exactly the dest rect size, so this cannot fail.
    let _ = grid.write_rect(dx0, dy0, dw, dh, &out);
}

/// Apply a Free Transform to a smart layer by transforming the SOURCE.
///
/// `spec` is the transform the user performed on the layer as it looks now, so
/// its scale is relative to the current footprint. In source terms that is
/// `(current / natural) * spec.scale`.
pub fn transform_smart_grid(
    grid: &mut TileGrid,
    source: &SmartSource,
    spec: &TransformSpec,
    current_w: f64,
    current_h: f64,
) -> Result<(), String> {
    // A whole source-sized grid: the transform is sampled from full-resolution
    // pixels, exactly as if the user had transformed the original image.
    let mut temp = TileGrid::new(source.width, source.height).map_err(|e| e.to_string())?;
    temp.write_rect(0, 0, source.width, source.height, &source.data)?;

    let fx = current_w / source.width as f64 * spec.scale_x;
    let fy = current_h / source.height as f64 * spec.scale_y;
    let old = content_bounds(grid).or_else(|| grid_bbox(grid));
    let (centre_x, centre_y) = match old {
        Some(r) => (r.x as f64 + r.w as f64 / 2.0, r.y as f64 + r.h as f64 / 2.0),
        None => (grid.width() as f64 / 2.0, grid.height() as f64 / 2.0),
    };
    transform_grid(
        &mut temp,
        &TransformSpec {
            angle_deg: spec.angle_deg,
            scale_x: fx,
            scale_y: fy,
            // transform_grid translates relative to ITS bbox centre, which for
            // the temp grid is the source's own centre.
            dx: centre_x + spec.dx - source.width as f64 / 2.0,
            dy: centre_y + spec.dy - source.height as f64 / 2.0,
        },
    );

    // Free the old tiles instead of painting transparency over them: an
    // allocated-but-transparent tile still counts in grid_bbox.
    grid.clear_allocated();
    let Some(bb) = content_bounds(&temp) else {
        return Ok(());
    };
    let mut out = vec![0u8; (bb.w * bb.h * 4) as usize];
    temp.read_rect(bb.x, bb.y, bb.w, bb.h, &mut out)?;
    grid.write_rect(bb.x, bb.y, bb.w, bb.h, &out)?;
    Ok(())
}

/// Is this a plausible smart source read from a project file?
pub fn normalize_smart_source(input: Option<&Value>) -> Option<SmartSource> {
    let raw = input?;
    let width = raw.get("width")?.as_f64()?;
    let height = raw.get("height")?.as_f64()?;
    if width.fract() != 0.0 || height.fract() != 0.0 {
        return None;
    }
    if width < 1.0 || height < 1.0 || width > MAX_DIM || height > MAX_DIM {
        return None;
    }
    let arr = raw.get("data")?.as_array()?;
    if arr.len() != (width as usize) * (height as usize) * 4 {
        return None;
    }
    let mut data = Vec::with_capacity(arr.len());
    for v in arr {
        data.push(u8::try_from(v.as_u64()?).ok()?);
    }
    Some(SmartSource {
        width: width as i64,
        height: height as i64,
        data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;
    use crate::transform::transform_layer;

    fn stripes() -> TileGrid {
        let mut g = TileGrid::new(64, 64).unwrap();
        let mut px = vec![0u8; 64 * 64 * 4];
        for y in 0..64usize {
            for x in 0..64usize {
                let o = (y * 64 + x) * 4;
                let on = (x / 2) % 2 == 0;
                px[o] = if on { 255 } else { 0 };
                px[o + 1] = if on { 255 } else { 0 };
                px[o + 2] = if on { 255 } else { 0 };
                px[o + 3] = 255;
            }
        }
        g.write_rect(0, 0, 64, 64, &px).unwrap();
        g
    }

    fn read_all(g: &TileGrid) -> Vec<u8> {
        let bb = grid_bbox(g).unwrap();
        let mut out = vec![0u8; (bb.w * bb.h * 4) as usize];
        g.read_rect(bb.x, bb.y, bb.w, bb.h, &mut out).unwrap();
        out
    }

    fn mean_abs_diff(a: &[u8], b: &[u8]) -> f64 {
        let n = a.len().min(b.len());
        let mut sum = 0u64;
        for i in 0..n {
            sum += (a[i] as i64 - b[i] as i64).unsigned_abs();
        }
        sum as f64 / n as f64 + (a.len().abs_diff(b.len()) as f64) / 4.0
    }

    fn spec(scale: f64) -> TransformSpec {
        TransformSpec {
            angle_deg: 0.0,
            scale_x: scale,
            scale_y: scale,
            dx: 0.0,
            dy: 0.0,
        }
    }

    #[test]
    fn source_is_the_bounding_box_pixel_for_pixel() {
        let g = stripes();
        let src = smart_source_from_grid(&g).unwrap();
        assert_eq!((src.width, src.height), (64, 64));
        assert_eq!(&src.data[..8], &read_all(&g)[..8]);
    }

    #[test]
    fn rendering_the_source_back_reproduces_the_pixels() {
        let mut g = stripes();
        let src = smart_source_from_grid(&g).unwrap();
        let before = read_all(&g);
        render_smart_into_grid(
            &mut g,
            &src,
            SmartRect {
                x: 0.0,
                y: 0.0,
                w: 64.0,
                h: 64.0,
            },
        );
        assert_eq!(read_all(&g), before);
    }

    #[test]
    fn shrink_then_grow_keeps_detail_a_plain_raster_loses() {
        let source = smart_source_from_grid(&stripes()).unwrap();
        let mut smart = stripes();
        transform_smart_grid(&mut smart, &source, &spec(0.25), 64.0, 64.0).unwrap();
        let small = content_bounds(&smart).unwrap();
        assert!(
            (14..=18).contains(&small.w),
            "expected ~16 px after a quarter scale, got {}",
            small.w
        );
        transform_smart_grid(
            &mut smart,
            &source,
            &spec(4.0),
            small.w as f64,
            small.h as f64,
        )
        .unwrap();

        let mut plain_doc = Document::new(64, 64).unwrap();
        let id = plain_doc.add_layer("plain");
        let original = read_all(&stripes());
        let layer = plain_doc.find_mut(id).unwrap();
        layer.grid.write_rect(0, 0, 64, 64, &original).unwrap();
        transform_layer(layer, &spec(0.25));
        transform_layer(layer, &spec(4.0));

        let smart_diff = mean_abs_diff(&read_all(&smart), &original);
        let plain_diff = mean_abs_diff(&read_all(&plain_doc.find(id).unwrap().grid), &original);
        assert!(
            smart_diff <= 2.0,
            "smart object should come back clean, mean difference {smart_diff:.1}"
        );
        assert!(
            smart_diff < plain_diff - 5.0,
            "smart must be measurably better than resampling twice (smart {smart_diff:.1}, plain {plain_diff:.1})"
        );
    }

    #[test]
    fn a_smart_source_is_validated_like_untrusted_input() {
        let good = serde_json::json!({
            "width": 2,
            "height": 2,
            "data": vec![0u8; 16],
        });
        assert!(normalize_smart_source(Some(&good)).is_some());
        assert!(normalize_smart_source(None).is_none());
        for bad in [
            serde_json::json!({"width": 0, "height": 2, "data": vec![0u8; 8]}),
            serde_json::json!({"width": 2.5, "height": 2, "data": vec![0u8; 20]}),
            serde_json::json!({"width": 3, "height": 3, "data": vec![0u8; 4]}),
            serde_json::json!({"width": 40000, "height": 2, "data": vec![0u8; 320000]}),
        ] {
            assert!(normalize_smart_source(Some(&bad)).is_none(), "{bad}");
        }
        assert!(normalize_smart_source(Some(&serde_json::json!({
            "width": 2, "height": 2, "data": [0, 1, 300, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
        })))
        .is_none());
    }
}
