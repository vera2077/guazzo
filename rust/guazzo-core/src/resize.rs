//! Image Size (resample every layer) and Canvas Size (re-anchor every layer in
//! a bigger/smaller canvas). Both return a NEW Document. Port of
//! `src/engine/resize.ts`.

use crate::document::{Document, Layer};
use crate::jsmath::to_u8_clamped;
use crate::sample::{empty_sample, read_grid_rgba, sample_premul, straight_rgb};
use crate::textmap::{recipe_after_move, recipe_after_scale};
use crate::tile::TileGrid;
use crate::TILE;

/// Bilinear resample of a grid into a NEW grid of the given size. Destination →
/// source mapping with edge clamp.
pub fn resample_grid(grid: &TileGrid, new_w: i64, new_h: i64) -> Result<TileGrid, String> {
    let w = grid.width() as i64;
    let h = grid.height() as i64;
    let mut out = TileGrid::new(new_w, new_h).map_err(|e| e.to_string())?;
    if w == new_w && h == new_h {
        grid.for_each_tile_ref(|t, tx, ty| {
            let _ = out.write_rect(
                tx * TILE as i64,
                ty * TILE as i64,
                TILE as i64,
                TILE as i64,
                &t.data[..],
            );
        });
        return Ok(out);
    }
    let src = read_grid_rgba(grid, w, h)?;
    let mut dst = vec![0u8; (new_w * new_h * 4) as usize];
    let fx = w as f64 / new_w as f64;
    let fy = h as f64 / new_h as f64;
    let mut s = empty_sample();
    for y in 0..new_h {
        let sy = (y as f64 + 0.5) * fy - 0.5;
        for x in 0..new_w {
            let sx = (x as f64 + 0.5) * fx - 0.5;
            sample_premul(&src, w as usize, h as usize, sx, sy, &mut s, true);
            let d = ((y * new_w + x) * 4) as usize;
            if s.a > 0.0 {
                let rgb = straight_rgb(&s);
                dst[d] = to_u8_clamped(rgb[0]);
                dst[d + 1] = to_u8_clamped(rgb[1]);
                dst[d + 2] = to_u8_clamped(rgb[2]);
            }
            dst[d + 3] = to_u8_clamped(s.a * 255.0);
        }
    }
    // Write tile by tile and skip fully transparent slices: writing the whole
    // canvas would allocate every tile and turn a sparse layer into 256 tiles.
    let mut ty = 0;
    while ty < new_h {
        let th = (TILE as i64).min(new_h - ty);
        let mut tx = 0;
        while tx < new_w {
            let tw = (TILE as i64).min(new_w - tx);
            let mut any = false;
            for y in 0..th {
                let base = (((ty + y) * new_w + tx) * 4) as usize;
                if !any && (0..tw as usize).any(|i| dst[base + i * 4 + 3] != 0) {
                    any = true;
                }
            }
            if any {
                let mut buf = vec![0u8; (tw * th * 4) as usize];
                for y in 0..th {
                    let base = (((ty + y) * new_w + tx) * 4) as usize;
                    buf[(y * tw * 4) as usize..((y + 1) * tw * 4) as usize]
                        .copy_from_slice(&dst[base..base + (tw * 4) as usize]);
                }
                let _ = out.write_rect(tx, ty, tw, th, &buf);
            }
            tx += TILE as i64;
        }
        ty += TILE as i64;
    }
    Ok(out)
}

/// Image Size: resample every layer (and scale text metadata) to newW×newH.
pub fn resize_document(doc: &Document, new_w: i64, new_h: i64) -> Result<Document, String> {
    let mut out = Document::new(new_w, new_h).map_err(|e| e.to_string())?;
    let fx = new_w as f64 / doc.width as f64;
    let fy = new_h as f64 / doc.height as f64;
    out.layers = scale_layers(&doc.layers, new_w, new_h, fx, fy)?;
    Ok(out)
}

fn scale_layers(
    layers: &[Layer],
    new_w: i64,
    new_h: i64,
    fx: f64,
    fy: f64,
) -> Result<Vec<Layer>, String> {
    let mut out = Vec::with_capacity(layers.len());
    for layer in layers {
        let mut nl = layer.clone();
        nl.grid = resample_grid(&layer.grid, new_w, new_h)?;
        nl.mask = match layer.mask.as_ref() {
            Some(m) => Some(resample_grid(m, new_w, new_h)?),
            None => None,
        };
        if let Some(recipe) = layer.text_data.as_ref() {
            nl.text_data = Some(recipe_after_scale(recipe, fx, fy));
        }
        nl.children = scale_layers(&layer.children, new_w, new_h, fx, fy)?;
        out.push(nl);
    }
    Ok(out)
}

/// Canvas Size: keep pixels, re-anchor in a new canvas. `ax`/`ay`: 0 = left/top,
/// 0.5 = center, 1 = right/bottom.
pub fn canvas_resize_document(
    doc: &Document,
    new_w: i64,
    new_h: i64,
    ax: f64,
    ay: f64,
) -> Result<Document, String> {
    let dx = ((new_w - doc.width) as f64 * ax).round() as i64;
    let dy = ((new_h - doc.height) as f64 * ay).round() as i64;
    reanchor_document(doc, new_w, new_h, dx, dy)
}

/// Crop: same machinery as Canvas Size, content shifted by (-x,-y).
pub fn crop_document(doc: &Document, x: i64, y: i64, w: i64, h: i64) -> Result<Document, String> {
    let cw = 1.max((doc.width - x).min(w));
    let ch = 1.max((doc.height - y).min(h));
    reanchor_document(doc, cw, ch, -x, -y)
}

fn reanchor_document(
    doc: &Document,
    new_w: i64,
    new_h: i64,
    dx: i64,
    dy: i64,
) -> Result<Document, String> {
    let mut out = Document::new(new_w, new_h).map_err(|e| e.to_string())?;
    out.layers = reanchor_layers(&doc.layers, new_w, new_h, dx, dy)?;
    Ok(out)
}

fn reanchor_layers(
    layers: &[Layer],
    new_w: i64,
    new_h: i64,
    dx: i64,
    dy: i64,
) -> Result<Vec<Layer>, String> {
    let mut out = Vec::with_capacity(layers.len());
    for layer in layers {
        let mut nl = layer.clone();
        nl.grid = TileGrid::new(new_w, new_h).map_err(|e| e.to_string())?;
        copy_tiles(&layer.grid, &mut nl.grid, dx, dy);
        nl.mask = match layer.mask.as_ref() {
            Some(m) => {
                let mut nm = TileGrid::new(new_w, new_h).map_err(|e| e.to_string())?;
                copy_tiles(m, &mut nm, dx, dy);
                Some(nm)
            }
            None => None,
        };
        if let Some(recipe) = layer.text_data.as_ref() {
            nl.text_data = Some(recipe_after_move(recipe, dx as f64, dy as f64));
        }
        nl.children = reanchor_layers(&layer.children, new_w, new_h, dx, dy)?;
        out.push(nl);
    }
    Ok(out)
}

fn copy_tiles(src: &TileGrid, dst: &mut TileGrid, dx: i64, dy: i64) {
    src.for_each_tile_ref(|t, tx, ty| {
        let _ = dst.write_rect(
            tx * TILE as i64 + dx,
            ty * TILE as i64 + dy,
            TILE as i64,
            TILE as i64,
            &t.data[..],
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::LayerKind;
    use serde_json::json;

    fn read_px(g: &TileGrid, w: i64, x: i64, y: i64) -> [u8; 4] {
        let mut buf = vec![0u8; 4];
        g.read_rect(x, y, 1, 1, &mut buf).unwrap();
        let _ = w;
        [buf[0], buf[1], buf[2], buf[3]]
    }

    #[test]
    fn identity_resample_is_byte_exact() {
        let mut g = TileGrid::new(64, 64).unwrap();
        g.fill_rect(10, 10, 30, 30, [200, 100, 50, 255]);
        g.fill_rect(300, 5, 40, 40, [1, 2, 3, 200]);
        let out = resample_grid(&g, 64, 64).unwrap();
        let a = read_grid_rgba(&g, 64, 64).unwrap();
        let b = read_grid_rgba(&out, 64, 64).unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn upscale_keeps_corners() {
        let mut g = TileGrid::new(2, 2).unwrap();
        g.fill_rect(0, 0, 1, 1, [255, 0, 0, 255]);
        g.fill_rect(1, 0, 1, 1, [0, 255, 0, 255]);
        g.fill_rect(0, 1, 1, 1, [0, 0, 255, 255]);
        g.fill_rect(1, 1, 1, 1, [255, 255, 255, 255]);
        let out = resample_grid(&g, 4, 4).unwrap();
        assert_eq!(read_px(&out, 4, 0, 0), [255, 0, 0, 255]);
        assert_eq!(read_px(&out, 4, 3, 3), [255, 255, 255, 255]);
    }

    #[test]
    fn downscale_solid_stays_solid() {
        let mut g = TileGrid::new(8, 8).unwrap();
        g.fill_rect(0, 0, 8, 8, [10, 20, 30, 255]);
        let out = resample_grid(&g, 4, 4).unwrap();
        assert_eq!(read_grid_rgba(&out, 4, 4).unwrap()[0..4], [10, 20, 30, 255]);
        let b = read_grid_rgba(&out, 4, 4).unwrap();
        assert_eq!(&b[60..64], &[10, 20, 30, 255]);
    }

    #[test]
    fn resize_scales_pixels_and_text() {
        let mut doc = Document::new(100, 100).unwrap();
        let l = doc.add_layer("t");
        doc.find_mut(l)
            .unwrap()
            .grid
            .fill_rect(10, 10, 20, 20, [255, 0, 0, 255]);
        doc.find_mut(l).unwrap().text_data = Some(json!({
            "lines": [[{"text":"Hi","bold":false,"italic":false,"underline":false,"strike":false,"font":"Arial"}]],
            "x": 10, "y": 20, "w": 30, "h": 40, "size": 16, "color": [0,0,0]
        }));
        let out = resize_document(&doc, 50, 50).unwrap();
        assert_eq!(out.width, 50);
        let m = out.layers[0].text_data.as_ref().unwrap();
        assert_eq!(m["x"], 5.0);
        assert_eq!(m["y"], 10.0);
        assert_eq!(m["w"], 15.0);
        assert_eq!(m["size"], 8.0);
        assert_eq!(read_px(&out.layers[0].grid, 50, 5, 5)[3], 255);
        assert_eq!(read_px(&out.layers[0].grid, 50, 4, 4)[3], 0);
    }

    #[test]
    fn canvas_anchor_top_left_vs_bottom_right() {
        let mut doc = Document::new(4, 4).unwrap();
        let l = doc.add_layer("l");
        doc.find_mut(l)
            .unwrap()
            .grid
            .fill_rect(0, 0, 4, 4, [255, 255, 255, 255]);
        let tl = canvas_resize_document(&doc, 8, 8, 0.0, 0.0).unwrap();
        assert_eq!(read_px(&tl.layers[0].grid, 8, 3, 3)[0], 255);
        assert_eq!(read_px(&tl.layers[0].grid, 8, 4, 4)[3], 0);
        let br = canvas_resize_document(&doc, 8, 8, 1.0, 1.0).unwrap();
        assert_eq!(read_px(&br.layers[0].grid, 8, 4, 4)[0], 255);
        assert_eq!(read_px(&br.layers[0].grid, 8, 3, 3)[3], 0);
        doc.find_mut(l).unwrap().text_data = Some(json!({
            "lines": [[{"text":"x","bold":false,"italic":false,"underline":false,"strike":false,"font":"A"}]],
            "x": 1, "y": 2, "w": 1, "h": 1, "size": 10, "color": [0,0,0]
        }));
        let shifted = canvas_resize_document(&doc, 8, 8, 0.0, 0.0).unwrap();
        assert_eq!(shifted.layers[0].text_data.as_ref().unwrap()["x"], 1.0);
    }

    #[test]
    fn geometry_keeps_tree_and_mask_polarity() {
        let mut doc = Document::new(64, 64).unwrap();
        let group = doc.add_group("Folder");
        let child = doc.add_layer_to(group, "Child").unwrap();
        doc.find_mut(child)
            .unwrap()
            .grid
            .fill_rect(5, 5, 4, 4, [10, 200, 30, 255]);
        let hidden = doc.add_layer("Hide mask");
        doc.find_mut(hidden)
            .unwrap()
            .grid
            .fill_rect(20, 20, 4, 4, [250, 250, 250, 255]);
        let m = doc.attach_mask(hidden).unwrap();
        m.fill_rect(0, 0, 64, 64, [255, 255, 255, 255]);
        doc.find_mut(hidden).unwrap().mask_hide = Some(true);
        let out = crop_document(&doc, 0, 0, 32, 32).unwrap();
        assert_eq!(out.layers.len(), 2);
        assert_eq!(out.layers[0].kind, LayerKind::Group);
        assert_eq!(out.layers[0].children.len(), 1);
        assert_eq!(read_px(&out.layers[0].children[0].grid, 32, 5, 5)[0], 10);
        assert_eq!(out.layers[1].mask_hide, Some(true));
    }

    #[test]
    fn image_size_writes_only_tiles_with_pixels() {
        let mut doc = Document::new(600, 600).unwrap();
        let l = doc.add_layer("Sparse");
        doc.find_mut(l)
            .unwrap()
            .grid
            .write_rect(10, 10, 1, 1, &[10, 20, 30, 255])
            .unwrap();
        let next = resize_document(&doc, 900, 900).unwrap();
        assert!(next.layers[0].grid.allocated() <= 4);
    }
}
