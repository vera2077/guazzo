//! `.cube` 3D lookup tables as a live adjustment.
//!
//! Sampling is trilinear; parsing is deliberately strict so a half-parsed
//! table can never render as a plausible but wrong picture.

use serde::{Deserialize, Serialize};

pub const MAX_LUT_SIZE: usize = 65;
pub const MIN_LUT_SIZE: usize = 2;
const MAX_CUBE_TEXT: usize = 48 * 1024 * 1024;
const MAX_ROWS: usize = 3 * MAX_LUT_SIZE * MAX_LUT_SIZE * MAX_LUT_SIZE + 64;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LookupTable {
    pub name: String,
    pub size: usize,
    pub domain_min: [f64; 3],
    pub domain_max: [f64; 3],
    /// `size³ × 3` floats, red varying fastest.
    pub data: Vec<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct LutParseResult {
    pub table: Option<LookupTable>,
    pub error: Option<String>,
}

impl LutParseResult {
    fn err(msg: impl Into<String>) -> Self {
        Self {
            table: None,
            error: Some(msg.into()),
        }
    }
}

fn js_number(part: &str) -> Option<f64> {
    // The shapes real exporters write; also accepts JS's 0x/0b/0o prefixes.
    let p = part.trim();
    if p.is_empty() {
        return Some(0.0);
    }
    if let Some(rest) = p.strip_prefix("0x").or_else(|| p.strip_prefix("0X")) {
        return u64::from_str_radix(rest, 16).ok().map(|v| v as f64);
    }
    if let Some(rest) = p.strip_prefix("0b").or_else(|| p.strip_prefix("0B")) {
        return u64::from_str_radix(rest, 2).ok().map(|v| v as f64);
    }
    if let Some(rest) = p.strip_prefix("0o").or_else(|| p.strip_prefix("0O")) {
        return u64::from_str_radix(rest, 8).ok().map(|v| v as f64);
    }
    p.parse::<f64>().ok()
}

fn parse_triple(parts: &[&str], line: usize) -> Result<[f64; 3], String> {
    if parts.len() < 3 {
        return Err(format!("line {line}: expected three numbers"));
    }
    let mut out = [0.0; 3];
    for (i, slot) in out.iter_mut().enumerate() {
        let Some(v) = js_number(parts[i]) else {
            return Err(format!("line {line}: \"{}\" is not a number", parts[i]));
        };
        if !v.is_finite() {
            return Err(format!("line {line}: \"{}\" is not a number", parts[i]));
        }
        *slot = v;
    }
    Ok(out)
}

impl LookupTable {
    /// Parses the text of a `.cube` file.
    pub fn parse(text: &str, fallback_name: &str) -> LutParseResult {
        if text.len() > MAX_CUBE_TEXT {
            return LutParseResult::err("this .cube is too large to parse");
        }
        let line_count = text.bytes().filter(|&b| b == b'\n').count() + 1;
        if line_count > MAX_ROWS {
            return LutParseResult::err("this .cube has far more rows than any table can hold");
        }
        let mut size = 0usize;
        let mut title = String::new();
        let mut domain_min = [0.0; 3];
        let mut domain_max = [1.0; 3];
        let mut saw_one_d = false;
        let mut data: Vec<f64> = Vec::new();

        for (i, raw) in text.split('\n').enumerate() {
            let line = raw.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let parts: Vec<&str> = line.split_whitespace().collect();
            let head = parts[0].to_ascii_uppercase();
            match head.as_str() {
                "TITLE" => {
                    let rest = line.find(' ').map(|p| &line[p + 1..]).unwrap_or("");
                    title = rest.trim_matches('"').to_string();
                    continue;
                }
                "LUT_3D_SIZE" => {
                    let n =
                        js_number(parts.get(1).copied().unwrap_or("")).filter(|v| v.is_finite());
                    let Some(n) = n else {
                        return LutParseResult::err(format!(
                            "line {}: LUT_3D_SIZE must be an integer {MIN_LUT_SIZE}..{MAX_LUT_SIZE}",
                            i + 1
                        ));
                    };
                    if n.fract() != 0.0 || n < MIN_LUT_SIZE as f64 || n > MAX_LUT_SIZE as f64 {
                        return LutParseResult::err(format!(
                            "line {}: LUT_3D_SIZE must be an integer {MIN_LUT_SIZE}..{MAX_LUT_SIZE}",
                            i + 1
                        ));
                    }
                    size = n as usize;
                    continue;
                }
                "LUT_1D_SIZE" => {
                    saw_one_d = true;
                    continue;
                }
                "DOMAIN_MIN" | "DOMAIN_MAX" => {
                    let Ok(t) = parse_triple(&parts[1..], i + 1) else {
                        return LutParseResult::err(parse_triple(&parts[1..], i + 1).unwrap_err());
                    };
                    if head == "DOMAIN_MIN" {
                        domain_min = t;
                    } else {
                        domain_max = t;
                    }
                    continue;
                }
                _ => {}
            }
            if head
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
            {
                // Unknown keyword (LUT_3D_INPUT_RANGE, exporter comments).
                continue;
            }
            let Ok(t) = parse_triple(&parts, i + 1) else {
                return LutParseResult::err(parse_triple(&parts, i + 1).unwrap_err());
            };
            data.extend_from_slice(&t);
            if data.len() > 3 * MAX_LUT_SIZE.pow(3)
                || (size > 0 && data.len() > size * size * size * 3)
            {
                return LutParseResult::err(format!(
                    "more colour rows than a {size}×{size}×{size} table can hold"
                ));
            }
        }

        if saw_one_d && size == 0 {
            return LutParseResult::err(
                "this is a 1D table; use Curves instead (per-channel curves)",
            );
        }
        if size == 0 {
            return LutParseResult::err("no LUT_3D_SIZE line — this is not a 3D .cube");
        }
        let expected = size * size * size * 3;
        if data.len() != expected {
            return LutParseResult::err(format!(
                "expected {} colour rows for size {size}, found {}",
                expected / 3,
                data.len() / 3
            ));
        }
        for c in 0..3 {
            if domain_max[c].partial_cmp(&domain_min[c]) != Some(std::cmp::Ordering::Greater) {
                return LutParseResult::err("DOMAIN_MAX must be greater than DOMAIN_MIN");
            }
        }
        let name = if title.is_empty() {
            fallback_name.to_string()
        } else {
            title
        };
        LutParseResult {
            table: Some(LookupTable {
                name,
                size,
                domain_min,
                domain_max,
                data,
            }),
            error: None,
        }
    }

    fn sample_channel(&self, r: f64, g: f64, b: f64) -> [f64; 3] {
        let n = self.size;
        let max = (n - 1) as f64;
        let norm = |v: f64, c: usize| -> f64 {
            let t = (v / 255.0 - self.domain_min[c]) / (self.domain_max[c] - self.domain_min[c]);
            (t.clamp(0.0, 1.0)) * max
        };
        let tr = norm(r, 0);
        let tg = norm(g, 1);
        let tb = norm(b, 2);
        let r0 = tr.floor() as usize;
        let g0 = tg.floor() as usize;
        let b0 = tb.floor() as usize;
        let r1 = (r0 + 1).min(n - 1);
        let g1 = (g0 + 1).min(n - 1);
        let b1 = (b0 + 1).min(n - 1);
        let fr = tr - r0 as f64;
        let fg = tg - g0 as f64;
        let fb = tb - b0 as f64;

        // .cube stores red varying fastest: ((b*n + g)*n + r)*3.
        let at = |ri: usize, gi: usize, bi: usize, c: usize| -> f64 {
            self.data
                .get(((bi * n + gi) * n + ri) * 3 + c)
                .copied()
                .unwrap_or(0.0)
        };
        let lerp = |a: f64, b: f64, t: f64| a + (b - a) * t;
        let mut out = [0.0; 3];
        for (c, slot) in out.iter_mut().enumerate() {
            let c00 = lerp(at(r0, g0, b0, c), at(r1, g0, b0, c), fr);
            let c10 = lerp(at(r0, g1, b0, c), at(r1, g1, b0, c), fr);
            let c01 = lerp(at(r0, g0, b1, c), at(r1, g0, b1, c), fr);
            let c11 = lerp(at(r0, g1, b1, c), at(r1, g1, b1, c), fr);
            let c0 = lerp(c00, c10, fg);
            let c1 = lerp(c01, c11, fg);
            *slot = (lerp(c0, c1, fb).clamp(0.0, 1.0) * 255.0).round();
        }
        out
    }

    /// Applies the table to one pixel; returns 0..255 channels.
    pub fn apply(&self, r: f64, g: f64, b: f64) -> [f64; 3] {
        self.sample_channel(r, g, b)
    }

    /// True when this is the identity cube.
    pub fn is_identity(&self) -> bool {
        let n = self.size;
        let max = (n - 1) as f64;
        for ri in 0..n {
            for gi in 0..n {
                for bi in 0..n {
                    let idx = ((bi * n + gi) * n + ri) * 3;
                    let want = [ri as f64 / max, gi as f64 / max, bi as f64 / max];
                    for (c, w) in want.iter().enumerate() {
                        if (self.data.get(idx + c).copied().unwrap_or(0.0) - *w).abs() > 1e-4 {
                            return false;
                        }
                    }
                }
            }
        }
        true
    }

    /// Rebuilds the `.cube` text; values carry six decimals.
    pub fn cube_text(&self) -> String {
        let f = |v: f64| format!("{v:.6}");
        let mut lines = vec![
            "# written by Guazzo".to_string(),
            format!("TITLE \"{}\"", self.name.replace('"', "'")),
            format!("LUT_3D_SIZE {}", self.size),
            format!(
                "DOMAIN_MIN {} {} {}",
                f(self.domain_min[0]),
                f(self.domain_min[1]),
                f(self.domain_min[2])
            ),
            format!(
                "DOMAIN_MAX {} {} {}",
                f(self.domain_max[0]),
                f(self.domain_max[1]),
                f(self.domain_max[2])
            ),
        ];
        for row in self.data.chunks_exact(3) {
            lines.push(format!("{} {} {}", f(row[0]), f(row[1]), f(row[2])));
        }
        lines.join("\n") + "\n"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(n: usize) -> LookupTable {
        let max = (n - 1) as f64;
        let mut data = Vec::with_capacity(n * n * n * 3);
        for bi in 0..n {
            for gi in 0..n {
                for ri in 0..n {
                    data.push(ri as f64 / max);
                    data.push(gi as f64 / max);
                    data.push(bi as f64 / max);
                }
            }
        }
        LookupTable {
            name: "Identity".into(),
            size: n,
            domain_min: [0.0; 3],
            domain_max: [1.0; 3],
            data,
        }
    }

    #[test]
    fn parses_identity_and_samples_exactly() {
        let text = identity(2).cube_text();
        let parsed = LookupTable::parse(&text, "fallback");
        let table = parsed.table.expect("parse");
        assert_eq!(table.size, 2);
        assert_eq!(table.apply(0.0, 0.0, 0.0), [0.0, 0.0, 0.0]);
        assert_eq!(table.apply(255.0, 255.0, 255.0), [255.0, 255.0, 255.0]);
        assert!(table.is_identity());
    }

    #[test]
    fn trilinear_interpolates_between_corners() {
        let mut t = identity(3);
        // Invert red by flipping the red coordinate of every cell.
        for bi in 0..3 {
            for gi in 0..3 {
                for ri in 0..3 {
                    let idx = ((bi * 3 + gi) * 3 + ri) * 3;
                    t.data[idx] = (2 - ri) as f64 / 2.0;
                }
            }
        }
        assert_eq!(t.apply(128.0, 0.0, 0.0), [127.0, 0.0, 0.0]);
        assert!(!t.is_identity());
    }

    #[test]
    fn name_falls_back_and_domain_is_honoured() {
        let mut t = identity(2);
        t.domain_min = [0.0, 0.0, 0.0];
        t.domain_max = [2.0, 1.0, 1.0];
        let text = t.cube_text();
        let parsed = LookupTable::parse(&text, "file.cube").table.unwrap();
        assert_eq!(parsed.apply(255.0, 255.0, 255.0)[0], 128.0);
        let no_title = "LUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1";
        assert_eq!(
            LookupTable::parse(no_title, "file.cube")
                .table
                .unwrap()
                .name,
            "file.cube"
        );
    }

    #[test]
    fn refuses_instead_of_half_parsing() {
        let e = |s: &str| LookupTable::parse(s, "x").error.unwrap();
        assert!(e("LUT_1D_SIZE 2").contains("1D table"));
        assert!(e("TITLE \"x\"").contains("no LUT_3D_SIZE"));
        assert!(e("LUT_3D_SIZE 1").contains("integer 2..65"));
        assert!(e("LUT_3D_SIZE 2").contains("expected 8 colour rows"));
        assert!(e("LUT_3D_SIZE 2\nDOMAIN_MIN 1 1 1\nDOMAIN_MAX 0 0 0\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1").contains("DOMAIN_MAX"));
        assert!(e("LUT_3D_SIZE 2\n0 0 nope").contains("is not a number"));
    }

    #[test]
    fn cube_text_round_trips() {
        let t = identity(2);
        let back = LookupTable::parse(&t.cube_text(), "x").table.unwrap();
        assert_eq!(back.data, t.data);
    }

    #[test]
    fn overlong_table_stops_early() {
        let mut text = String::from("LUT_3D_SIZE 2\n");
        for _ in 0..100 {
            text.push_str("0 0 0\n");
        }
        assert!(LookupTable::parse(&text, "x")
            .error
            .unwrap()
            .contains("more colour rows"));
    }
}
