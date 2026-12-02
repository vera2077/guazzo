//! Canonical character-span helpers for the text recipe (ADR-051).
//! The recipe stores runs as arrays of segments with `text` plus style fields;
//! these helpers convert between character indices and UTF-16 offsets, split
//! runs at character boundaries, restyle a character range and coalesce equal
//! adjacent styles. They operate on `serde_json::Value` because `Layer.text_data`
//! is stored as JSON in both the project format and the PSD bridge.

use serde_json::{Map, Value};

fn as_array<'a>(value: &'a Value, name: &str) -> Result<&'a Vec<Value>, String> {
    value
        .as_array()
        .ok_or_else(|| format!("textspans: {name} must be an array"))
}

fn seg_object(seg: &Value) -> Result<&Map<String, Value>, String> {
    seg.as_object()
        .ok_or_else(|| "textspans: segment must be an object".to_string())
}

fn seg_text(seg: &Value) -> Result<&str, String> {
    seg.get("text")
        .and_then(Value::as_str)
        .ok_or_else(|| "textspans: segment text must be a string".to_string())
}

fn with_text(seg: &Value, text: String) -> Result<Value, String> {
    let mut obj = seg_object(seg)?.clone();
    obj.insert("text".to_string(), Value::String(text));
    Ok(Value::Object(obj))
}

/// Number of UTF-16 code units in `text` (the unit PSD style runs use).
pub fn utf16_len(text: &str) -> usize {
    text.encode_utf16().count()
}

/// UTF-16 offset of the start of the `char_index`-th scalar value.
pub fn char_to_utf16_offset(text: &str, char_index: usize) -> usize {
    text.chars().take(char_index).map(|c| c.len_utf16()).sum()
}

/// Scalar index for a UTF-16 offset. An offset inside a surrogate pair snaps
/// to the start of that scalar, so a range never splits an emoji.
pub fn utf16_to_char_index(text: &str, utf16_offset: usize) -> usize {
    let mut used = 0usize;
    let mut index = 0usize;
    for ch in text.chars() {
        let width = ch.len_utf16();
        if used + width > utf16_offset {
            return index;
        }
        used += width;
        index += 1;
    }
    index
}

/// Split one line of segments at a scalar index, returning (left, right).
pub fn split_line(segments: &Value, char_index: usize) -> Result<(Value, Value), String> {
    let list = as_array(segments, "line")?;
    let mut left = Vec::new();
    let mut right = Vec::new();
    let mut position = 0usize;
    for seg in list {
        let text = seg_text(seg)?;
        let count = text.chars().count();
        if char_index <= position {
            right.push(seg.clone());
        } else if char_index >= position + count {
            left.push(seg.clone());
        } else {
            let cut = char_index - position;
            let prefix: String = text.chars().take(cut).collect();
            let suffix: String = text.chars().skip(cut).collect();
            if !prefix.is_empty() {
                left.push(with_text(seg, prefix)?);
            }
            if !suffix.is_empty() {
                right.push(with_text(seg, suffix)?);
            }
        }
        position += count;
    }
    Ok((Value::Array(left), Value::Array(right)))
}

fn style_of(seg: &Value) -> Result<Map<String, Value>, String> {
    let mut style = seg_object(seg)?.clone();
    style.remove("text");
    Ok(style)
}

/// Merge adjacent segments whose style fields are identical.
pub fn coalesce_line(segments: &Value) -> Result<Value, String> {
    let list = as_array(segments, "line")?;
    let mut out: Vec<Value> = Vec::new();
    for seg in list {
        let style = style_of(seg)?;
        if let Some(last) = out.last_mut() {
            if style_of(last)? == style {
                let combined = format!("{}{}", seg_text(last)?, seg_text(seg)?);
                *last = with_text(last, combined)?;
                continue;
            }
        }
        out.push(seg.clone());
    }
    Ok(Value::Array(out))
}

/// Coalesce every line in a recipe's `lines` array.
pub fn coalesce_lines(lines: &Value) -> Result<Value, String> {
    let list = as_array(lines, "lines")?;
    let mut out = Vec::with_capacity(list.len());
    for line in list {
        out.push(coalesce_line(line)?);
    }
    Ok(Value::Array(out))
}

/// Apply style fields from `patch` to the scalar range [start, end) on `line`,
/// splitting runs at the boundaries and coalescing the result. `start`/`end`
/// are scalar indices; use [`utf16_to_char_index`] to convert PSD/DOM offsets.
pub fn restyle_range(
    lines: &Value,
    line: usize,
    start: usize,
    end: usize,
    patch: &Value,
) -> Result<Value, String> {
    if start > end {
        return Err("textspans: start must not exceed end".to_string());
    }
    let list = as_array(lines, "lines")?;
    let target = list
        .get(line)
        .ok_or_else(|| format!("textspans: line {line} out of range"))?;
    let patch_obj = patch
        .as_object()
        .ok_or_else(|| "textspans: patch must be an object".to_string())?;
    let (left, rest) = split_line(target, start)?;
    let (middle, right) = split_line(&rest, end - start)?;
    let mut styled = Vec::new();
    for seg in as_array(&middle, "middle")? {
        let mut obj = seg_object(seg)?.clone();
        for (key, value) in patch_obj {
            if key != "text" {
                obj.insert(key.clone(), value.clone());
            }
        }
        styled.push(Value::Object(obj));
    }
    let styled = coalesce_line(&Value::Array(styled))?;
    let mut merged = Vec::new();
    merged.extend(as_array(&left, "left")?.iter().cloned());
    merged.extend(as_array(&styled, "styled")?.iter().cloned());
    merged.extend(as_array(&right, "right")?.iter().cloned());
    let merged = coalesce_line(&Value::Array(merged))?;
    let mut out = list.clone();
    out[line] = merged;
    Ok(Value::Array(out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn utf16_offsets_survive_surrogate_pairs() {
        let text = "a😀b";
        assert_eq!(text.chars().count(), 3);
        assert_eq!(utf16_len(text), 4);
        assert_eq!(char_to_utf16_offset(text, 0), 0);
        assert_eq!(char_to_utf16_offset(text, 1), 1);
        assert_eq!(char_to_utf16_offset(text, 2), 3);
        assert_eq!(utf16_to_char_index(text, 0), 0);
        assert_eq!(utf16_to_char_index(text, 1), 1);
        assert_eq!(utf16_to_char_index(text, 2), 1); // mid-surrogate snaps back
        assert_eq!(utf16_to_char_index(text, 3), 2);
        assert_eq!(utf16_to_char_index(text, 4), 3);
    }

    #[test]
    fn split_line_does_not_split_an_emoji() {
        let line = json!([{"text": "a😀b", "bold": false}]);
        let split_at = utf16_to_char_index("a😀b", 2);
        assert_eq!(split_at, 1);
        let (left, right) = split_line(&line, split_at).expect("split");
        assert_eq!(left, json!([{"text": "a", "bold": false}]));
        assert_eq!(right, json!([{"text": "😀b", "bold": false}]));
    }

    #[test]
    fn restyle_range_splits_and_merges() {
        let lines = json!([[{"text": "hello", "bold": false}, {"text": " world", "bold": false}]]);
        let out = restyle_range(
            &lines,
            0,
            1,
            4,
            &json!({"bold": true, "color": [255, 0, 0]}),
        )
        .expect("restyle");
        assert_eq!(
            out,
            json!([[
                {"text": "h", "bold": false},
                {"text": "ell", "bold": true, "color": [255, 0, 0]},
                {"text": "o world", "bold": false}
            ]])
        );
    }

    #[test]
    fn coalesce_merges_equal_styles_only() {
        let line = json!([
            {"text": "a", "bold": false},
            {"text": "b", "bold": false},
            {"text": "c", "bold": true},
            {"text": "d", "bold": true}
        ]);
        assert_eq!(
            coalesce_line(&line).expect("coalesce"),
            json!([
                {"text": "ab", "bold": false},
                {"text": "cd", "bold": true}
            ])
        );
    }

    #[test]
    fn coalesce_lines_keeps_line_count() {
        let lines = json!([
            [{"text": "a"}, {"text": "b"}],
            [{"text": "c"}]
        ]);
        assert_eq!(
            coalesce_lines(&lines).expect("coalesce lines"),
            json!([[{"text": "ab"}], [{"text": "c"}]])
        );
    }
}
