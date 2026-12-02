//! The Rust port of `src/engine/blend.ts`.
//!
//! The source works on JS numbers and `Uint8ClampedArray`; this port keeps the
//! same double-precision arithmetic and applies the same ToUint8Clamp rule at
//! the buffer write, so recorded byte results match exactly.

#![forbid(unsafe_code)]

use serde_json::Value;

/// Port of `clamp01` (`src/engine/blend.ts:24`).
pub fn clamp01(v: f64) -> Result<f64, String> {
    Ok(v.clamp(0.0, 1.0))
}

/// JS `Math.min` keeps NaN; Rust's `f64::min` does not.
fn js_min(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a < b {
        a
    } else {
        b
    }
}

/// JS `Math.max` keeps NaN; Rust's `f64::max` does not.
fn js_max(a: f64, b: f64) -> f64 {
    if a.is_nan() || b.is_nan() {
        f64::NAN
    } else if a > b {
        a
    } else {
        b
    }
}

/// Palette index read: a missing element is `undefined`, which becomes NaN in
/// arithmetic, exactly like the source's `src[i]!` after array indexing.
fn get(v: &[f64], i: usize) -> f64 {
    v.get(i).copied().unwrap_or(f64::NAN)
}

/// ToUint8Clamp (ECMA-262): NaN and non-positive are 0, >=255 is 255, the rest
/// round half to even. This is what assigning to a `Uint8ClampedArray` does.
fn to_u8_clamped(v: f64) -> u8 {
    if v.is_nan() || v <= 0.0 {
        0
    } else if v >= 255.0 {
        255
    } else {
        v.round_ties_even() as u8
    }
}

fn lum(r: f64, g: f64, b: f64) -> f64 {
    0.3 * r + 0.59 * g + 0.11 * b
}

fn clip(c: &mut [f64; 3]) {
    let l = lum(c[0], c[1], c[2]);
    let n = js_min(js_min(c[0], c[1]), c[2]);
    let x = js_max(js_max(c[0], c[1]), c[2]);
    if n < 0.0 {
        for v in c.iter_mut() {
            *v = l + ((*v - l) * l) / (l - n);
        }
    }
    if x > 1.0 {
        for v in c.iter_mut() {
            *v = l + ((*v - l) * (1.0 - l)) / (x - l);
        }
    }
}

fn set_lum(c: &mut [f64; 3], l: f64) {
    let d = l - lum(c[0], c[1], c[2]);
    c[0] += d;
    c[1] += d;
    c[2] += d;
    clip(c);
}

fn sat(r: f64, g: f64, b: f64) -> f64 {
    js_max(js_max(r, g), b) - js_min(js_min(r, g), b)
}

/// W3C setSat. Strict comparisons preserve the source's lowest-index tie
/// handling.
fn set_sat(o: &mut [f64; 3], r: f64, g: f64, b: f64, s: f64) {
    let mut lo = r;
    let mut lo_i = 0usize;
    let mut hi = r;
    let mut hi_i = 0usize;
    if g < lo {
        lo = g;
        lo_i = 1;
    } else if g > hi {
        hi = g;
        hi_i = 1;
    }
    if b < lo {
        lo = b;
        lo_i = 2;
    } else if b > hi {
        hi = b;
        hi_i = 2;
    }
    o[0] = 0.0;
    o[1] = 0.0;
    o[2] = 0.0;
    if hi > lo {
        let mid_i = 3 - lo_i - hi_i;
        let mid = match mid_i {
            0 => r,
            1 => g,
            _ => b,
        };
        o[mid_i] = ((mid - lo) * s) / (hi - lo);
        o[hi_i] = s;
    }
}

/// Separable channel blend `B(Cb, Cs)`. Both inputs are normalized 0..1.
fn channel_blend(mode: &str, cb: f64, cs: f64) -> f64 {
    match mode {
        "normal" => cs,
        "multiply" => cb * cs,
        "screen" => cb + cs - cb * cs,
        "darken" => {
            if cb < cs {
                cb
            } else {
                cs
            }
        }
        "lighten" => {
            if cb > cs {
                cb
            } else {
                cs
            }
        }
        "color-dodge" => {
            if cs >= 1.0 {
                1.0
            } else {
                js_min(1.0, cb / (1.0 - cs))
            }
        }
        "color-burn" => {
            if cs <= 0.0 {
                0.0
            } else {
                1.0 - js_min(1.0, (1.0 - cb) / cs)
            }
        }
        "linear-burn" => clamp01(cb + cs - 1.0).unwrap(),
        "linear-dodge" => clamp01(cb + cs).unwrap(),
        "overlay" => {
            if cb <= 0.5 {
                2.0 * cb * cs
            } else {
                1.0 - 2.0 * (1.0 - cb) * (1.0 - cs)
            }
        }
        "hard-light" => {
            if cs <= 0.5 {
                2.0 * cb * cs
            } else {
                1.0 - 2.0 * (1.0 - cb) * (1.0 - cs)
            }
        }
        "soft-light" => {
            if cs <= 0.5 {
                cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb)
            } else {
                let d = if cb <= 0.25 {
                    ((16.0 * cb - 12.0) * cb + 4.0) * cb
                } else {
                    cb.sqrt()
                };
                cb + (2.0 * cs - 1.0) * (d - cb)
            }
        }
        "vivid-light" => {
            if cs <= 0.5 {
                if cs <= 0.0 {
                    0.0
                } else {
                    1.0 - js_min(1.0, (1.0 - cb) / (2.0 * cs))
                }
            } else if cs >= 1.0 {
                1.0
            } else {
                js_min(1.0, cb / (1.0 - (2.0 * cs - 1.0)))
            }
        }
        "linear-light" => clamp01(cb + 2.0 * cs - 1.0).unwrap(),
        "pin-light" => {
            if cs <= 0.5 {
                js_min(2.0 * cs, cb)
            } else {
                js_max(2.0 * cs - 1.0, cb)
            }
        }
        "hard-mix" => {
            let v = if cs <= 0.5 {
                if cs <= 0.0 {
                    0.0
                } else {
                    1.0 - js_min(1.0, (1.0 - cb) / (2.0 * cs))
                }
            } else if cs >= 1.0 {
                1.0
            } else {
                js_min(1.0, cb / (1.0 - (2.0 * cs - 1.0)))
            };
            if v >= 0.5 { 1.0 } else { 0.0 }
        }
        "difference" => (cb - cs).abs(),
        "exclusion" => cb + cs - 2.0 * cb * cs,
        "subtract" => clamp01(cb - cs).unwrap(),
        "divide" => {
            if cs <= 0.0 {
                1.0
            } else {
                js_min(1.0, cb / cs)
            }
        }
        // darker-color/lighter-color are decided on luminance in composite;
        // everything else is the W3C default.
        _ => cs,
    }
}

/// Port of `compositePixel`; writes straight RGBA bytes, like the JS version
/// writing into a `Uint8ClampedArray`. `src` and `dst` are straight-alpha
/// bytes 0..255 (one pixel each).
pub fn composite_pixel_f64(
    mode: &str,
    src: [f64; 4],
    dst: [f64; 4],
    out: &mut [f64; 4],
    x: f64,
    y: f64,
) {
    let [sr, sg, sb, sa] = src;
    let [dr, dg, db, da] = dst;

    if mode == "behind" {
        composite_pixel_f64("normal", dst, src, out, x, y);
        return;
    }
    if mode == "clear" {
        out[0] = dr;
        out[1] = dg;
        out[2] = db;
        out[3] = da * (1.0 - sa / 255.0);
        return;
    }

    let mut as_ = sa / 255.0;
    if mode == "dissolve" {
        let h = (x * 12.9898 + y * 78.233).sin() * 43758.5453;
        let frac = h - h.floor();
        as_ = if frac < as_ { 1.0 } else { 0.0 };
    }

    let ab = da / 255.0;
    let ao = as_ + ab * (1.0 - as_);
    if ao == 0.0 {
        *out = [0.0, 0.0, 0.0, 0.0];
        return;
    }

    let cb0 = dr / 255.0;
    let cb1 = dg / 255.0;
    let cb2 = db / 255.0;
    let cs0 = sr / 255.0;
    let cs1 = sg / 255.0;
    let cs2 = sb / 255.0;

    let (br, bg, bb);
    if mode == "darker-color" || mode == "lighter-color" {
        let pick_cs = if mode == "darker-color" {
            lum(cs0, cs1, cs2) < lum(cb0, cb1, cb2)
        } else {
            lum(cs0, cs1, cs2) > lum(cb0, cb1, cb2)
        };
        if pick_cs {
            br = cs0;
            bg = cs1;
            bb = cs2;
        } else {
            br = cb0;
            bg = cb1;
            bb = cb2;
        }
    } else if mode == "hue" || mode == "saturation" || mode == "color" || mode == "luminosity" {
        let lcb = lum(cb0, cb1, cb2);
        let mut bc = [cb0, cb1, cb2];
        let mut cs = [0.0f64; 3];
        match mode {
            "hue" => {
                set_sat(&mut cs, cs0, cs1, cs2, sat(cb0, cb1, cb2));
                set_lum(&mut cs, lcb);
                br = cs[0];
                bg = cs[1];
                bb = cs[2];
            }
            "saturation" => {
                set_sat(&mut bc, cb0, cb1, cb2, sat(cs0, cs1, cs2));
                set_lum(&mut bc, lcb);
                br = bc[0];
                bg = bc[1];
                bb = bc[2];
            }
            "color" => {
                cs = [cs0, cs1, cs2];
                set_lum(&mut cs, lcb);
                br = cs[0];
                bg = cs[1];
                bb = cs[2];
            }
            _ => {
                set_lum(&mut bc, lum(cs0, cs1, cs2));
                br = bc[0];
                bg = bc[1];
                bb = bc[2];
            }
        }
    } else {
        br = channel_blend(mode, cb0, cs0);
        bg = channel_blend(mode, cb1, cs1);
        bb = channel_blend(mode, cb2, cs2);
    }

    let k = 255.0 / ao;
    out[0] = k * ((1.0 - ab) * as_ * cs0 + ab * as_ * br + (1.0 - as_) * ab * cb0);
    out[1] = k * ((1.0 - ab) * as_ * cs1 + ab * as_ * bg + (1.0 - as_) * ab * cb1);
    out[2] = k * ((1.0 - ab) * as_ * cs2 + ab * as_ * bb + (1.0 - as_) * ab * cb2);
    out[3] = ao * 255.0;
}

/// Byte-facing wrapper used by recorded cases and the document compositor.
pub fn composite_pixel(
    mode: &str,
    src: [f64; 4],
    dst: [f64; 4],
    out: &mut [u8; 4],
    x: f64,
    y: f64,
) {
    let mut tmp = [0.0f64; 4];
    composite_pixel_f64(mode, src, dst, &mut tmp, x, y);
    for (dst, v) in out.iter_mut().zip(tmp) {
        *dst = to_u8_clamped(v);
    }
}

/// Port of `blendPixel` (`src/engine/blend.ts:188`).
pub fn blend_pixel(
    mode: Value,
    src: Vec<f64>,
    dst: Vec<f64>,
    x: Option<f64>,
    y: Option<f64>,
) -> Result<Value, String> {
    let mode = mode.as_str().unwrap_or("");
    let x = x.unwrap_or(0.0);
    let y = y.unwrap_or(0.0);
    let mut out = [0u8; 4];
    composite_pixel(
        mode,
        [get(&src, 0), get(&src, 1), get(&src, 2), get(&src, 3)],
        [get(&dst, 0), get(&dst, 1), get(&dst, 2), get(&dst, 3)],
        &mut out,
        x,
        y,
    );
    Ok(serde_json::json!([out[0], out[1], out[2], out[3]]))
}
