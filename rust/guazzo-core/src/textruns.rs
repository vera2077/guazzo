//! One place that answers "what size and colour is this text run?".
//!
//! Port of `app/src/engine/textruns.ts`; the rasteriser, PSD writer and editor
//! must agree on these answers.

pub struct TextRunStyle {
    pub size: Option<f64>,
    pub color: Option<[f64; 3]>,
}

pub struct TextRunBase {
    pub size: f64,
    pub color: [f64; 3],
}

fn clamp_size(v: f64) -> f64 {
    if v.is_nan() {
        return f64::NAN;
    }
    1.0f64.max(1000.0f64.min(v))
}

pub fn run_font_size(seg: &TextRunStyle, base: &TextRunBase) -> f64 {
    let px = seg.size.unwrap_or(base.size);
    if !px.is_finite() {
        return clamp_size(base.size);
    }
    clamp_size(px)
}

pub fn run_colour(seg: &TextRunStyle, base: &TextRunBase) -> [u8; 3] {
    let c = seg.color.unwrap_or(base.color);
    let mut out = [0u8; 3];
    for (i, &v) in c.iter().enumerate() {
        let v = if v.is_finite() { v } else { 0.0 };
        let clamped = 0.0f64.max(255.0f64.min((v + 0.5).floor()));
        out[i] = clamped as u8;
    }
    out
}

pub fn run_font(
    bold: bool,
    italic: bool,
    font: &str,
    size: Option<f64>,
    base: &TextRunBase,
) -> String {
    let px = run_font_size(&TextRunStyle { size, color: None }, base);
    let italic = if italic { "italic " } else { "" };
    let bold = if bold { "bold " } else { "" };
    format!("{italic}{bold}{px}px {font}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base() -> TextRunBase {
        TextRunBase {
            size: 24.0,
            color: [10.0, 20.0, 30.0],
        }
    }

    #[test]
    fn size_override_wins_and_clamps() {
        let b = base();
        assert_eq!(
            run_font_size(
                &TextRunStyle {
                    size: Some(99.0),
                    color: None
                },
                &b
            ),
            99.0
        );
        assert_eq!(
            run_font_size(
                &TextRunStyle {
                    size: Some(4000.0),
                    color: None
                },
                &b
            ),
            1000.0
        );
        assert_eq!(
            run_font_size(
                &TextRunStyle {
                    size: Some(-4.0),
                    color: None
                },
                &b
            ),
            1.0
        );
        assert_eq!(
            run_font_size(
                &TextRunStyle {
                    size: None,
                    color: None
                },
                &b
            ),
            24.0
        );
    }

    #[test]
    fn colour_override_wins_and_rounds() {
        let b = base();
        assert_eq!(
            run_colour(
                &TextRunStyle {
                    size: None,
                    color: Some([1.6, 2.4, 300.0])
                },
                &b
            ),
            [2, 2, 255]
        );
        assert_eq!(
            run_colour(
                &TextRunStyle {
                    size: None,
                    color: None
                },
                &b
            ),
            [10, 20, 30]
        );
    }

    #[test]
    fn font_string_matches_canvas_syntax() {
        let b = base();
        assert_eq!(
            run_font(true, true, "Inter", Some(18.0), &b),
            "italic bold 18px Inter"
        );
        assert_eq!(run_font(false, false, "Inter", None, &b), "24px Inter");
    }
}
