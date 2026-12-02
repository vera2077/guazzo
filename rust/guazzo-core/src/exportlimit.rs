//! Export-canvas budget and the refusal wording.

pub const MAX_EXPORT_CANVAS_BYTES: f64 = 256.0 * 1024.0 * 1024.0;

fn largest_percent(w: f64, h: f64) -> u32 {
    let bytes = w * h * 4.0;
    (1.0f64).max(
        100.0f64
            .min((MAX_EXPORT_CANVAS_BYTES / bytes).sqrt() * 100.0)
            .floor(),
    ) as u32
}

/// Pure refusal for the scaled-export canvas; `None` means it fits.
pub fn export_refusal(w: f64, h: f64, format: &str) -> Option<String> {
    if !w.is_finite() || !h.is_finite() || w < 1.0 || h < 1.0 {
        return Some("Export dimensions are invalid.".into());
    }
    let bytes = w * h * 4.0;
    if bytes <= MAX_EXPORT_CANVAS_BYTES {
        return None;
    }
    let percent = largest_percent(w, h);
    let gb = format!("{:.2}", bytes / 1_000_000_000.0);
    Some(format!(
        "This {} export is {} × {} ({} GB in RGBA). Export at {} % or lower.",
        format.to_uppercase(),
        w as i64,
        h as i64,
        gb,
        percent
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_sizes_fit() {
        assert!(export_refusal(8192.0, 8192.0, "png").is_none());
        assert!(export_refusal(4096.0, 4096.0, "png").is_none());
    }

    #[test]
    fn oversized_export_names_the_largest_percent() {
        let msg = export_refusal(16384.0, 16384.0, "png").unwrap();
        assert!(msg.contains("16384 × 16384"));
        assert!(msg.contains("Export at 50 % or lower"));
    }

    #[test]
    fn budget_is_the_destination_canvas_not_the_source() {
        assert!(export_refusal(6000.0, 6000.0, "png").is_none());
        assert!(export_refusal(12000.0, 12000.0, "png").is_some());
    }

    #[test]
    fn invalid_dimensions_are_refused() {
        assert!(export_refusal(f64::NAN, 10.0, "png").is_some());
        assert!(export_refusal(0.0, 10.0, "png").is_some());
        assert!(export_refusal(10.0, -1.0, "png").is_some());
    }

    #[test]
    fn format_is_uppercased() {
        let msg = export_refusal(16384.0, 16384.0, "jpeg").unwrap();
        assert!(msg.starts_with("This JPEG export"));
    }
}
