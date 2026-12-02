//! Polygon → selection mask, ported from `app/src/engine/polyselect.ts`.
//!
//! A degenerate outline returns `None` instead of replacing a real selection
//! with an empty mask.

use crate::mask::SelectionMask;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PolygonRule {
    NonZero,
    EvenOdd,
}

/// Build an antialiased selection from a polygon outline.
pub fn polygon_mask(
    width: i64,
    height: i64,
    points: &[[f64; 2]],
    rule: PolygonRule,
) -> Option<SelectionMask> {
    if points.len() < 3 {
        return None;
    }
    let mut mask = SelectionMask::new(width, height);
    if mask.select_polygon(points, rule == PolygonRule::NonZero) {
        Some(mask)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mask::PixelMask;

    #[test]
    fn triangle_produces_a_filled_mask() {
        let mask = polygon_mask(
            40,
            40,
            &[[4.0, 4.0], [36.0, 4.0], [20.0, 34.0]],
            PolygonRule::NonZero,
        )
        .unwrap();
        assert!(mask.alpha_at(20, 12) > 200);
        assert_eq!(mask.alpha_at(2, 2), 0);
    }

    #[test]
    fn fewer_than_three_points_is_refused() {
        assert!(polygon_mask(40, 40, &[], PolygonRule::NonZero).is_none());
        assert!(polygon_mask(40, 40, &[[4.0, 4.0]], PolygonRule::NonZero).is_none());
        assert!(polygon_mask(40, 40, &[[4.0, 4.0], [30.0, 4.0]], PolygonRule::NonZero).is_none());
    }

    #[test]
    fn outline_entirely_outside_has_no_pixels() {
        assert!(polygon_mask(
            20,
            20,
            &[[100.0, 100.0], [140.0, 100.0], [120.0, 140.0]],
            PolygonRule::NonZero
        )
        .is_none());
    }

    #[test]
    fn collinear_outline_is_refused() {
        assert!(polygon_mask(
            40,
            40,
            &[[4.0, 4.0], [20.0, 4.0], [36.0, 4.0]],
            PolygonRule::NonZero
        )
        .is_none());
    }
}
