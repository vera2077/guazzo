//! Non-destructive filter recipes, shared by preview and destructive bake.
//!
//! A FilterRecipe stores only an id (matching the native app's FilterOp::id),
//! a clamped amount and an enabled flag - never a selection rect. Both the
//! compositor (on a temporary clone) and the bake action (on stored pixels)
//! call apply_filter_stack, so preview and bake are byte-identical.

use crate::document::FilterRecipe;
use crate::filter::{apply_filter, FilterKind, FilterOptions};
use crate::filters2::{self, CloudMode, F2Rect, MinMaxMode, PolarMode, RadialMode, SpherizeMode};
use crate::tile::TileGrid;

pub const MAX_FILTER_RECIPES: usize = 32;

/// Canonical amount ranges, with the same values as the native app's
/// FILTER_SPECS. Unknown ids have no range and are never stored.
const RANGES: &[(&str, f64, f64)] = &[
    ("gaussian", 1.0, 25.0),
    ("motion", 1.0, 60.0),
    ("radial-zoom", 1.0, 100.0),
    ("radial-spin", 1.0, 100.0),
    ("box", 1.0, 30.0),
    ("sharpen", 1.0, 100.0),
    ("unsharp", 1.0, 100.0),
    ("noise", 1.0, 100.0),
    ("median", 1.0, 6.0),
    ("dust", 1.0, 5.0),
    ("pinch", 1.0, 100.0),
    ("spherize", 1.0, 100.0),
    ("twirl", 1.0, 360.0),
    ("ripple", 1.0, 40.0),
    ("wave", 1.0, 40.0),
    ("polar", 0.0, 1.0),
    ("find-edges", 0.0, 0.0),
    ("emboss", 30.0, 300.0),
    ("solarize", 1.0, 254.0),
    ("trace", 1.0, 254.0),
    ("oil", 1.0, 8.0),
    ("clouds", 1.0, 40.0),
    ("difference-clouds", 1.0, 40.0),
    ("lens-flare", 10.0, 200.0),
    ("mosaic", 2.0, 64.0),
    ("crystallize", 3.0, 40.0),
    ("high-pass", 1.0, 40.0),
    ("offset", 1.0, 200.0),
    ("minimum", 1.0, 8.0),
    ("maximum", 1.0, 8.0),
];

/// Amount range for a known filter id, or None for an unknown id.
pub fn amount_range(id: &str) -> Option<(f64, f64)> {
    RANGES
        .iter()
        .find(|(key, _, _)| *key == id)
        .map(|(_, lo, hi)| (*lo, *hi))
}

/// Build a recipe from untrusted input: unknown ids and non-finite amounts
/// are dropped; finite amounts are clamped into the shared range.
pub fn normalize_recipe(id: &str, amount: f64, enabled: bool) -> Option<FilterRecipe> {
    let (lo, hi) = amount_range(id)?;
    if !amount.is_finite() {
        return None;
    }
    Some(FilterRecipe {
        id: id.to_string(),
        amount: amount.clamp(lo, hi),
        enabled,
    })
}

/// Apply one recipe to the whole grid with no mask; see the app's
/// run_filter_op for the destructive one-shot equivalent.
pub fn apply_filter_recipe(grid: &mut TileGrid, recipe: &FilterRecipe) -> Result<(), String> {
    let (lo, hi) = amount_range(&recipe.id)
        .ok_or_else(|| format!("filter_stack: unknown filter \"{}\"", recipe.id))?;
    let amount = if recipe.amount.is_finite() {
        recipe.amount.clamp(lo, hi)
    } else {
        lo
    };
    let w = grid.width() as i64;
    let h = grid.height() as i64;
    let rect = F2Rect {
        x: 0.0,
        y: 0.0,
        w: w as f64,
        h: h as f64,
    };
    match recipe.id.as_str() {
        "gaussian" => apply_filter(
            grid,
            0,
            0,
            w,
            h,
            FilterOptions {
                kind: FilterKind::Blur,
                amount,
            },
            None,
        ),
        "motion" => filters2::motion_blur(grid, rect, 0.0, amount, None),
        "radial-zoom" => filters2::radial_blur(grid, rect, amount, RadialMode::Zoom, None, None),
        "radial-spin" => filters2::radial_blur(grid, rect, amount, RadialMode::Spin, None, None),
        "box" => filters2::box_blur(grid, rect, amount, 2, None),
        "sharpen" => apply_filter(
            grid,
            0,
            0,
            w,
            h,
            FilterOptions {
                kind: FilterKind::Sharpen,
                amount,
            },
            None,
        ),
        "unsharp" => apply_filter(
            grid,
            0,
            0,
            w,
            h,
            FilterOptions {
                kind: FilterKind::Unsharp,
                amount,
            },
            None,
        ),
        "noise" => apply_filter(
            grid,
            0,
            0,
            w,
            h,
            FilterOptions {
                kind: FilterKind::Noise,
                amount,
            },
            None,
        ),
        "median" => filters2::median_filter(grid, rect, amount, None),
        "dust" => filters2::dust_scratches(grid, rect, amount, None),
        "pinch" => filters2::spherize(grid, rect, amount, SpherizeMode::Pinch),
        "spherize" => filters2::spherize(grid, rect, amount, SpherizeMode::Spherize),
        "twirl" => filters2::twirl(grid, rect, amount),
        "ripple" => filters2::ripple(grid, rect, amount, 30.0, 0.0),
        "wave" => filters2::wave(grid, rect, amount, 60.0, 0.0),
        "polar" => filters2::polar_coordinates(
            grid,
            rect,
            if amount < 0.5 {
                PolarMode::RectToPolar
            } else {
                PolarMode::PolarToRect
            },
        ),
        "find-edges" => filters2::find_edges(grid, rect, None),
        "emboss" => filters2::emboss(grid, rect, amount, 3.0, 100.0),
        "solarize" => filters2::solarize(grid, rect, amount),
        "trace" => filters2::trace_contour(grid, rect, amount),
        "oil" => filters2::oil_paint(grid, rect, amount, 12),
        "clouds" => filters2::clouds(
            grid,
            rect,
            amount.round().clamp(1.0, 40.0) as u32,
            1.0,
            CloudMode::Clouds,
        ),
        "difference-clouds" => filters2::clouds(
            grid,
            rect,
            amount.round().clamp(1.0, 40.0) as u32,
            1.0,
            CloudMode::Difference,
        ),
        "lens-flare" => filters2::lens_flare(
            grid,
            rect,
            rect.x + rect.w / 2.0,
            rect.y + rect.h / 2.0,
            amount,
        ),
        "mosaic" => apply_filter(
            grid,
            0,
            0,
            w,
            h,
            FilterOptions {
                kind: FilterKind::Pixelate,
                amount,
            },
            None,
        ),
        "crystallize" => filters2::crystallize(grid, rect, amount),
        "high-pass" => filters2::high_pass(grid, rect, amount),
        "offset" => filters2::offset_filter(grid, rect, amount, (amount / 2.0).round()),
        "minimum" => filters2::min_max(grid, rect, amount, MinMaxMode::Minimum),
        "maximum" => filters2::min_max(grid, rect, amount, MinMaxMode::Maximum),
        _ => return Err(format!("filter_stack: unknown filter \"{}\"", recipe.id)),
    }
    Ok(())
}

/// Apply enabled recipes in order, capped at MAX_FILTER_RECIPES.
pub fn apply_filter_stack(grid: &mut TileGrid, recipes: &[FilterRecipe]) -> Result<(), String> {
    for recipe in recipes.iter().take(MAX_FILTER_RECIPES) {
        if recipe.enabled {
            apply_filter_recipe(grid, recipe)?;
        }
    }
    Ok(())
}
