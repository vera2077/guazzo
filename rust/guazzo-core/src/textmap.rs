//! A text layer is pixels PLUS a recipe (`textData`); geometry has to move
//! both or the recipe goes stale. Port of `src/engine/textmap.ts`.

use serde_json::{Number, Value};
use std::cmp::Ordering;

/// Deep copy of a recipe (serde_json Values are owned, so clone is deep).
pub fn clone_recipe(m: &Value) -> Value {
    m.clone()
}

fn num(m: &Value, key: &str) -> f64 {
    m.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}

/// Write a JSON number, keeping integral results as integers so project files
/// do not gain `.0` tails the TypeScript never wrote.
fn set_num(m: &mut Value, key: &str, v: f64) {
    let Some(obj) = m.as_object_mut() else { return };
    if !v.is_finite() {
        return;
    }
    let n = if v.fract() == 0.0 && v >= i64::MIN as f64 && v <= i64::MAX as f64 {
        Number::from(v as i64)
    } else {
        Number::from_f64(v).unwrap_or_else(|| Number::from(0))
    };
    obj.insert(key.to_string(), Value::Number(n));
}

fn opt_num(m: &Value, key: &str) -> Option<f64> {
    m.get(key).and_then(Value::as_f64).filter(|v| *v != 0.0)
}

/// Image Size / canvas resample: every pixel quantity scales with the document.
pub fn recipe_after_scale(m: &Value, fx: f64, fy: f64) -> Value {
    let mut out = clone_recipe(m);
    set_num(&mut out, "x", num(m, "x") * fx);
    set_num(&mut out, "y", num(m, "y") * fy);
    set_num(&mut out, "w", num(m, "w") * fx);
    set_num(&mut out, "h", num(m, "h") * fy);
    set_num(
        &mut out,
        "size",
        (num(m, "size") * (fx * fy).sqrt()).max(1.0),
    );
    if let Some(wrap) = opt_num(m, "wrap") {
        set_num(&mut out, "wrap", (wrap * fx).max(1.0));
    }
    if let Some(box_h) = opt_num(m, "boxH") {
        set_num(&mut out, "boxH", (box_h * fy).max(1.0));
    }
    out
}

/// Move / crop re-anchor: the recipe translates, nothing scales.
pub fn recipe_after_move(m: &Value, dx: f64, dy: f64) -> Value {
    let mut out = clone_recipe(m);
    set_num(&mut out, "x", num(m, "x") + dx);
    set_num(&mut out, "y", num(m, "y") + dy);
    out
}

/// Free Transform: translate + non-rotating positive scale can be expressed;
/// rotation or a mirror drops the recipe (None).
pub fn recipe_after_transform(
    m: &Value,
    angle_deg: f64,
    scale_x: f64,
    scale_y: f64,
    dx: f64,
    dy: f64,
    centre: Option<(f64, f64)>,
) -> Option<Value> {
    if (angle_deg % 360.0).abs() > 1e-6 {
        return None;
    }
    let (cx, cy) = centre?;
    if scale_x.partial_cmp(&0.0) != Some(Ordering::Greater)
        || scale_y.partial_cmp(&0.0) != Some(Ordering::Greater)
    {
        return None;
    }
    let mut out = clone_recipe(m);
    set_num(&mut out, "x", cx + (num(m, "x") - cx) * scale_x + dx);
    set_num(&mut out, "y", cy + (num(m, "y") - cy) * scale_y + dy);
    set_num(&mut out, "w", num(m, "w") * scale_x);
    set_num(&mut out, "h", num(m, "h") * scale_y);
    set_num(
        &mut out,
        "size",
        (num(m, "size") * (scale_x * scale_y).sqrt()).max(1.0),
    );
    if let Some(wrap) = opt_num(m, "wrap") {
        set_num(&mut out, "wrap", (wrap * scale_x).max(1.0));
    }
    if let Some(box_h) = opt_num(m, "boxH") {
        set_num(&mut out, "boxH", (box_h * scale_y).max(1.0));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn recipe(over: Value) -> Value {
        let mut base = json!({
            "lines": [[{"text":"hi","font":"Arial","bold":false,"italic":false,"underline":false,"strike":false}]],
            "x": 100, "y": 50, "w": 80, "h": 20, "size": 10, "color": [255,255,255],
            "wrap": 200, "boxH": 60
        });
        if let (Some(b), Some(o)) = (base.as_object_mut(), over.as_object()) {
            for (k, v) in o {
                b.insert(k.clone(), v.clone());
            }
        }
        base
    }

    #[test]
    fn scale_moves_wrap_and_box_h() {
        let out = recipe_after_scale(&recipe(json!({})), 2.0, 2.0);
        assert_eq!(out["x"], 200.0);
        assert_eq!(out["y"], 100.0);
        assert_eq!(out["w"], 160.0);
        assert_eq!(out["h"], 40.0);
        assert_eq!(out["wrap"], 400.0);
        assert_eq!(out["boxH"], 120.0);
        assert_eq!(out["size"], 20.0);
    }

    #[test]
    fn anisotropic_scale_uses_each_axis() {
        let out = recipe_after_scale(&recipe(json!({})), 2.0, 0.5);
        assert_eq!(out["wrap"], 400.0);
        assert_eq!(out["boxH"], 30.0);
        assert_eq!(out["size"], 10.0);
    }

    #[test]
    fn move_translates_without_resizing() {
        let out = recipe_after_move(&recipe(json!({})), -12.0, 7.0);
        assert_eq!(out["x"], 88.0);
        assert_eq!(out["y"], 57.0);
        assert_eq!(out["wrap"], 200.0);
        assert_eq!(out["h"], 20.0);
    }

    #[test]
    fn transform_scales_about_centre_and_translates() {
        let m = recipe(json!({}));
        let out = recipe_after_transform(&m, 0.0, 2.0, 2.0, 10.0, -5.0, Some((140.0, 60.0)))
            .expect("axis-aligned recipe survives");
        assert_eq!(out["x"], 70.0);
        assert_eq!(out["y"], 40.0 - 5.0);
        assert_eq!(out["wrap"], 400.0);
        assert_eq!(out["boxH"], 120.0);
    }

    #[test]
    fn rotation_and_mirror_drop_recipe() {
        let m = recipe(json!({}));
        assert!(recipe_after_transform(&m, 90.0, 1.0, 1.0, 0.0, 0.0, Some((0.0, 0.0))).is_none());
        assert!(recipe_after_transform(&m, 0.0, -1.0, 1.0, 0.0, 0.0, Some((0.0, 0.0))).is_none());
        assert!(recipe_after_transform(&m, 0.0, 1.0, 1.0, 0.0, 0.0, None).is_none());
    }

    #[test]
    fn clone_is_deep_enough() {
        let m = recipe(json!({}));
        let mut c = clone_recipe(&m);
        c["lines"][0][0]["text"] = json!("bye");
        assert_eq!(m["lines"][0][0]["text"], "hi");
    }
}
