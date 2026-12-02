//! The JavaScript number semantics the engine relies on.

/// Assigning to a `Uint8ClampedArray`: clamp to 0..255, ties to even.
pub fn to_u8_clamped(v: f64) -> u8 {
    if v.is_nan() || v <= 0.0 {
        return 0;
    }
    if v >= 255.0 {
        return 255;
    }
    // round_ties_even is stable since Rust 1.77.
    v.round_ties_even() as u8
}

/// `Math.round`: ties toward +infinity.
pub fn js_round(v: f64) -> f64 {
    if !v.is_finite() {
        return v;
    }
    (v + 0.5).floor()
}

pub fn js_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a < b {
        a
    } else {
        b
    }
}

pub fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a > b {
        a
    } else {
        b
    }
}

pub fn clamp(v: f64, lo: f64, hi: f64) -> f64 {
    if v < lo {
        lo
    } else if v > hi {
        hi
    } else {
        v
    }
}
