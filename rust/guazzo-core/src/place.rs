//! Where a dropped image lands on the canvas. Port of `app/src/engine/place.ts`.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlaceRect {
    pub x: i64,
    pub y: i64,
    pub w: i64,
    pub h: i64,
    pub scale: f64,
}

fn round_or_one(v: f64) -> i64 {
    if !v.is_finite() {
        return 1;
    }
    let n = (v + 0.5).floor() as i64;
    if n == 0 {
        1
    } else {
        n.max(1)
    }
}

/// Fit `img_w × img_h` inside `doc_w × doc_h`, centred, never enlarging.
pub fn place_rect(img_w: f64, img_h: f64, doc_w: f64, doc_h: f64) -> PlaceRect {
    let sw = round_or_one(img_w);
    let sh = round_or_one(img_h);
    let dw = round_or_one(doc_w);
    let dh = round_or_one(doc_h);
    let scale = 1.0f64.min(dw as f64 / sw as f64).min(dh as f64 / sh as f64);
    let w = 1i64.max((sw as f64 * scale + 0.5).floor() as i64);
    let h = 1i64.max((sh as f64 * scale + 0.5).floor() as i64);
    PlaceRect {
        x: ((dw - w) as f64 / 2.0).floor() as i64,
        y: ((dh - h) as f64 / 2.0).floor() as i64,
        w,
        h,
        scale,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_image_is_centred_full_size() {
        let r = place_rect(100.0, 50.0, 800.0, 600.0);
        assert_eq!(
            r,
            PlaceRect {
                x: 350,
                y: 275,
                w: 100,
                h: 50,
                scale: 1.0
            }
        );
    }

    #[test]
    fn large_image_is_scaled_down() {
        let r = place_rect(1600.0, 900.0, 800.0, 600.0);
        assert_eq!((r.x, r.y, r.w, r.h), (0, 75, 800, 450));
        assert!(r.scale < 1.0);
    }

    #[test]
    fn wider_axis_decides_scale() {
        let r = place_rect(400.0, 1600.0, 800.0, 800.0);
        assert_eq!((r.x, r.y, r.w, r.h), (300, 0, 200, 800));
    }

    #[test]
    fn exact_fit_is_copy() {
        assert_eq!(
            place_rect(640.0, 480.0, 640.0, 480.0),
            PlaceRect {
                x: 0,
                y: 0,
                w: 640,
                h: 480,
                scale: 1.0
            }
        );
    }

    #[test]
    fn degenerate_sizes_are_one_pixel() {
        assert_eq!(
            place_rect(0.0, 0.0, 100.0, 100.0),
            PlaceRect {
                x: 49,
                y: 49,
                w: 1,
                h: 1,
                scale: 1.0
            }
        );
    }
}
