//! Baseline TIFF reader — port of `src/engine/tiff.ts`.
//!
//! Scope is deliberately what Photoshop and scanners emit for 8-bit images:
//! strips, uncompressed/LZW/PackBits, greyscale/RGB/palette, predictor 2.
//! Anything else is refused with a readable error rather than mis-decoded.

use crate::docmeta::{MAX_DIM, MAX_PIXELS};

pub const TIFF_PIXEL_BUDGET: f64 = MAX_PIXELS * 4.0;
const MAX_TAG_VALUES: u32 = 65535;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TiffImage {
    pub width: u32,
    pub height: u32,
    /// RGBA, 8 bits per channel, ready for `TileGrid::write_rect`.
    pub data: Vec<u8>,
}

#[derive(Debug, Clone)]
struct Entry {
    tag: u16,
    type_: u16,
    count: u32,
    value_offset: u32,
    inline: [u8; 4],
}

fn type_size(t: u16) -> u32 {
    match t {
        1 | 2 | 6 | 7 => 1,
        3 | 8 => 2,
        4 | 9 | 11 => 4,
        5 | 10 | 12 => 8,
        _ => 1,
    }
}

fn u16_at(v: &[u8], o: usize, le: bool) -> u16 {
    if le {
        u16::from_le_bytes([v[o], v[o + 1]])
    } else {
        u16::from_be_bytes([v[o], v[o + 1]])
    }
}

fn u32_at(v: &[u8], o: usize, le: bool) -> u32 {
    if le {
        u32::from_le_bytes([v[o], v[o + 1], v[o + 2], v[o + 3]])
    } else {
        u32::from_be_bytes([v[o], v[o + 1], v[o + 2], v[o + 3]])
    }
}

fn read_entries(v: &[u8], ifd_offset: u32, le: bool) -> Result<Vec<Entry>, String> {
    let off = ifd_offset as usize;
    if off + 2 > v.len() {
        return Err("tiff: IFD offset past end of file".into());
    }
    let count = u16_at(v, off, le) as usize;
    let mut out = Vec::with_capacity(count.min(4096));
    for i in 0..count {
        let base = off + 2 + i * 12;
        if base + 12 > v.len() {
            return Err("tiff: truncated IFD entry".into());
        }
        out.push(Entry {
            tag: u16_at(v, base, le),
            type_: u16_at(v, base + 2, le),
            count: u32_at(v, base + 4, le),
            value_offset: u32_at(v, base + 8, le),
            inline: [v[base + 8], v[base + 9], v[base + 10], v[base + 11]],
        });
    }
    Ok(out)
}

fn read_tag_numbers(v: &[u8], e: &Entry, le: bool, max: u32) -> Result<Vec<u32>, String> {
    if e.count > max {
        return Err(format!(
            "tiff: tag {} has too many values ({} limit {})",
            e.tag, e.count, max
        ));
    }
    let size = type_size(e.type_);
    let total = (size as u64) * (e.count as u64);
    if total > (MAX_TAG_VALUES as u64) * 8 {
        return Err(format!(
            "tiff: tag {} declares an invalid value size",
            e.tag
        ));
    }
    let mut out = Vec::with_capacity(e.count as usize);
    if total <= 4 {
        for i in 0..e.count as usize {
            let off = i * size as usize;
            match size {
                2 => {
                    let b = [
                        *e.inline.get(off).unwrap_or(&0),
                        *e.inline.get(off + 1).unwrap_or(&0),
                    ];
                    out.push(if le {
                        u16::from_le_bytes(b) as u32
                    } else {
                        u16::from_be_bytes(b) as u32
                    });
                }
                4 => {
                    let b = [
                        *e.inline.get(off).unwrap_or(&0),
                        *e.inline.get(off + 1).unwrap_or(&0),
                        *e.inline.get(off + 2).unwrap_or(&0),
                        *e.inline.get(off + 3).unwrap_or(&0),
                    ];
                    out.push(if le {
                        u32::from_le_bytes(b)
                    } else {
                        u32::from_be_bytes(b)
                    });
                }
                _ => out.push(*e.inline.get(off).unwrap_or(&0) as u32),
            }
        }
        return Ok(out);
    }
    let start = e.value_offset as usize;
    if start + total as usize > v.len() {
        return Err("tiff: tag value past end of file".into());
    }
    for i in 0..e.count as usize {
        let off = start + i * size as usize;
        out.push(match size {
            2 => u16_at(v, off, le) as u32,
            4 => u32_at(v, off, le),
            _ => v[off] as u32,
        });
    }
    Ok(out)
}

fn find_entry(entries: &[Entry], tag: u16) -> Option<&Entry> {
    entries.iter().find(|e| e.tag == tag)
}

fn require_entry(entries: &[Entry], tag: u16) -> Result<&Entry, String> {
    find_entry(entries, tag).ok_or_else(|| format!("tiff: required tag {tag} is missing"))
}

/// A present tag with zero values behaves like the JS `undefined`; callers that
/// care turn that into a specific refusal.
fn read_tag_opt(
    v: &[u8],
    entries: &[Entry],
    tag: u16,
    le: bool,
    fallback: Option<u32>,
) -> Result<Option<u32>, String> {
    let Some(e) = find_entry(entries, tag) else {
        return match fallback {
            Some(f) => Ok(Some(f)),
            None => Err(format!("tiff: required tag {tag} is missing")),
        };
    };
    Ok(read_tag_numbers(v, e, le, MAX_TAG_VALUES)?.first().copied())
}

fn read_tag(
    v: &[u8],
    entries: &[Entry],
    tag: u16,
    le: bool,
    fallback: Option<u32>,
) -> Result<u32, String> {
    read_tag_opt(v, entries, tag, le, fallback)?
        .ok_or_else(|| format!("tiff: required tag {tag} is missing"))
}

/// LZW (TIFF flavour: MSB-first codes, early change).
pub fn lzw_decode(src: &[u8], expected: usize) -> Result<Vec<u8>, String> {
    let mut out = vec![0u8; expected];
    let mut out_pos = 0usize;
    let mut bit_buf: u32 = 0;
    let mut bit_count: u32 = 0;
    let mut src_pos = 0usize;
    let mut code_width: u32 = 9;
    let mut next: usize = 258;
    let mut prev: Option<Vec<u8>> = None;
    let mut dict: Vec<Vec<u8>> = Vec::new();
    let reset = |dict: &mut Vec<Vec<u8>>, next: &mut usize, code_width: &mut u32| {
        dict.clear();
        for i in 0..256u16 {
            dict.push(vec![i as u8]);
        }
        dict.push(Vec::new());
        dict.push(Vec::new());
        *next = 258;
        *code_width = 9;
    };
    reset(&mut dict, &mut next, &mut code_width);

    let read_code =
        |bit_buf: &mut u32, bit_count: &mut u32, src_pos: &mut usize, code_width: u32| -> u32 {
            while *bit_count < code_width {
                if *src_pos >= src.len() {
                    return 257;
                }
                *bit_buf = (*bit_buf << 8) | src[*src_pos] as u32;
                *src_pos += 1;
                *bit_count += 8;
            }
            let shift = *bit_count - code_width;
            let c = (*bit_buf >> shift) & ((1u32 << code_width) - 1);
            *bit_count -= code_width;
            *bit_buf &= (1u32 << *bit_count) - 1;
            c
        };

    loop {
        let c = read_code(&mut bit_buf, &mut bit_count, &mut src_pos, code_width) as usize;
        if c == 257 {
            break;
        }
        if c == 256 {
            reset(&mut dict, &mut next, &mut code_width);
            prev = None;
            continue;
        }
        let entry: Vec<u8> = if c < next && c < dict.len() {
            dict[c].clone()
        } else if let Some(p) = &prev {
            let mut e = p.clone();
            e.push(p[0]);
            e
        } else {
            return Err("tiff: bad LZW code".into());
        };
        for &b in &entry {
            if out_pos < out.len() {
                out[out_pos] = b;
                out_pos += 1;
            }
        }
        if let Some(p) = &prev {
            if next >= 4096 {
                return Err("tiff: LZW dictionary overflow".into());
            }
            let mut e = p.clone();
            e.push(entry[0]);
            if next < dict.len() {
                dict[next] = e;
            } else {
                dict.push(e);
            }
            next += 1;
            if next + 1 >= (1usize << code_width) && code_width < 12 {
                code_width += 1;
            }
        }
        prev = Some(entry);
        if out_pos >= out.len() {
            break;
        }
    }
    if out_pos != expected {
        return Err("tiff: LZW stream produced the wrong amount of data".into());
    }
    Ok(out)
}

/// TIFF PackBits (RLE).
pub fn pack_bits_decode(src: &[u8], expected: usize) -> Vec<u8> {
    let mut out = vec![0u8; expected];
    let mut i = 0usize;
    let mut o = 0usize;
    while i < src.len() && o < expected {
        let n = src[i] as i8;
        i += 1;
        if n >= 0 {
            let count = n as usize + 1;
            for _ in 0..count {
                if o >= expected {
                    break;
                }
                out[o] = src.get(i).copied().unwrap_or(0);
                o += 1;
                i += 1;
            }
        } else if n != -128 {
            let count = 1 - n as isize;
            let byte = src.get(i).copied().unwrap_or(0);
            i += 1;
            for _ in 0..count {
                if o >= expected {
                    break;
                }
                out[o] = byte;
                o += 1;
            }
        }
    }
    out
}

fn undo_predictor(bytes: &mut [u8], width: usize, rows: usize, samples: usize) {
    let stride = width * samples;
    for row in 0..rows {
        let base = row * stride;
        for x in samples..stride {
            bytes[base + x] = bytes[base + x].wrapping_add(bytes[base + x - samples]);
        }
    }
}

/// Decode a baseline TIFF buffer to RGBA.
pub fn decode_tiff(buffer: &[u8]) -> Result<TiffImage, String> {
    if buffer.len() < 8 {
        return Err("tiff: file is too small".into());
    }
    let le = match (buffer[0], buffer[1]) {
        (0x49, 0x49) => true,
        (0x4d, 0x4d) => false,
        _ => return Err("tiff: not a TIFF file".into()),
    };
    let magic = u16_at(buffer, 2, le);
    if magic != 42 {
        return Err("tiff: unsupported TIFF version (BigTIFF is not supported)".into());
    }
    let entries = read_entries(buffer, u32_at(buffer, 4, le), le)?;

    let width = read_tag(buffer, &entries, 256, le, None)?;
    let height = read_tag(buffer, &entries, 257, le, None)?;
    if width < 1 || height < 1 {
        return Err("tiff: image has no pixels".into());
    }
    if width > MAX_DIM as u32 || height > MAX_DIM as u32 {
        return Err(format!(
            "tiff: {width} × {height} exceeds the {}px canvas limit",
            MAX_DIM as u32
        ));
    }
    let samples = match read_tag_opt(buffer, &entries, 277, le, Some(1))? {
        Some(v) => v,
        None => return Err("tiff: unsupported sample count undefined".into()),
    };
    if !(1..=4).contains(&samples) {
        return Err(format!("tiff: unsupported sample count {samples}"));
    }
    let px = width as u64 * height as u64;
    if px as f64 > MAX_PIXELS {
        return Err(format!(
            "tiff: {width} × {height} is larger than the {} megapixel limit",
            (MAX_PIXELS / (1024.0 * 1024.0)) as u32
        ));
    }
    if px as f64 * (4.0 + samples as f64) > 2.0 * TIFF_PIXEL_BUDGET {
        return Err(format!(
            "tiff: {width} × {height} is larger than the {} MB pixel budget",
            (TIFF_PIXEL_BUDGET / (1024.0 * 1024.0)).round() as u32
        ));
    }

    let bits_entry = require_entry(&entries, 258)?;
    let bits = read_tag_numbers(buffer, bits_entry, le, 4)?;
    if bits.iter().any(|b| *b != 8) {
        return Err("tiff: only 8 bits per sample is supported".into());
    }
    let photometric = read_tag(
        buffer,
        &entries,
        262,
        le,
        Some(if samples >= 3 { 2 } else { 1 }),
    )?;
    let compression = read_tag(buffer, &entries, 259, le, Some(1))?;
    let planar = read_tag(buffer, &entries, 284, le, Some(1))?;
    if planar != 1 {
        return Err("tiff: planar (separated) samples are not supported".into());
    }
    let predictor = read_tag(buffer, &entries, 317, le, Some(1))?;
    let orientation = read_tag(buffer, &entries, 274, le, Some(1))?;
    if orientation != 1 {
        return Err("tiff: only orientation 1 (top-left) is supported".into());
    }

    let rows_per_strip = read_tag(buffer, &entries, 278, le, Some(height))?;
    if rows_per_strip < 1 {
        return Err("tiff: RowsPerStrip must be positive".into());
    }
    let max_strips = 1u32.max(65535u32.min(height.div_ceil(rows_per_strip)));
    let strip_offsets = read_tag_numbers(buffer, require_entry(&entries, 273)?, le, max_strips)?;
    let strip_counts = read_tag_numbers(buffer, require_entry(&entries, 279)?, le, max_strips)?;
    if strip_offsets.is_empty() {
        return Err("tiff: no strip offsets".into());
    }

    let row_bytes = width as usize * samples as usize;
    let mut raw = vec![0u8; row_bytes * height as usize];
    let mut written_rows = 0u32;
    for (s, &offset) in strip_offsets.iter().enumerate() {
        if written_rows >= height {
            break;
        }
        let rows = rows_per_strip.min(height - written_rows);
        let want = row_bytes * rows as usize;
        let off = offset as usize;
        let len = strip_counts
            .get(s)
            .copied()
            .map(|v| v as usize)
            .unwrap_or_else(|| buffer.len().saturating_sub(off));
        if off + len > buffer.len() {
            return Err("tiff: strip past end of file".into());
        }
        let chunk = &buffer[off..off + len];
        let bytes: Vec<u8> = match compression {
            1 => {
                if chunk.len() < want {
                    return Err("tiff: strip is shorter than its declared size".into());
                }
                chunk[..want].to_vec()
            }
            5 => lzw_decode(chunk, want)?,
            32773 => pack_bits_decode(chunk, want),
            c => return Err(format!("tiff: unsupported compression {c}")),
        };
        let at = written_rows as usize * row_bytes;
        raw[at..at + want].copy_from_slice(&bytes[..want]);
        written_rows += rows;
    }
    if written_rows != height {
        return Err(format!(
            "tiff: strips cover {written_rows} of {height} rows"
        ));
    }
    if predictor == 2 {
        undo_predictor(&mut raw, width as usize, height as usize, samples as usize);
    }

    let mut data = vec![0u8; width as usize * height as usize * 4];
    if photometric == 3 {
        if samples != 1 {
            return Err("tiff: a palette image must have one sample per pixel".into());
        }
        let e = find_entry(&entries, 320).ok_or("tiff: palette image without a colour map")?;
        let cmap = read_tag_numbers(buffer, e, le, 768)?;
        let half = cmap.len() / 3;
        for (i, &idx) in raw
            .iter()
            .take(width as usize * height as usize)
            .enumerate()
        {
            let idx = idx as usize;
            let p = i * 4;
            data[p] = ((cmap.get(idx).copied().unwrap_or(0) >> 8) & 0xff) as u8;
            data[p + 1] = ((cmap.get(idx + half).copied().unwrap_or(0) >> 8) & 0xff) as u8;
            data[p + 2] = ((cmap.get(idx + half * 2).copied().unwrap_or(0) >> 8) & 0xff) as u8;
            data[p + 3] = 255;
        }
        return Ok(TiffImage {
            width,
            height,
            data,
        });
    }
    for i in 0..(width as usize * height as usize) {
        let base = i * samples as usize;
        let p = i * 4;
        if samples >= 3 {
            data[p] = raw[base];
            data[p + 1] = raw[base + 1];
            data[p + 2] = raw[base + 2];
            data[p + 3] = if samples >= 4 { raw[base + 3] } else { 255 };
        } else {
            let g = raw[base];
            let val = if photometric == 0 { 255 - g } else { g };
            data[p] = val;
            data[p + 1] = val;
            data[p + 2] = val;
            data[p + 3] = 255;
        }
    }
    Ok(TiffImage {
        width,
        height,
        data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone)]
    struct BuildOpts {
        width: u32,
        height: u32,
        samples: u8,
        rows: Vec<u8>,
        compression: u16,
        photometric: Option<u16>,
        big_endian: bool,
        predictor: Option<u16>,
    }

    fn opts(width: u32, height: u32, samples: u8, rows: Vec<u8>) -> BuildOpts {
        BuildOpts {
            width,
            height,
            samples,
            rows,
            compression: 1,
            photometric: None,
            big_endian: false,
            predictor: None,
        }
    }

    fn pack_bits_encode(src: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut i = 0usize;
        while i < src.len() {
            let mut run = 1usize;
            while i + run < src.len() && src[i + run] == src[i] && run < 128 {
                run += 1;
            }
            if run >= 3 {
                out.push((257 - run) as u8);
                out.push(src[i]);
                i += run;
            } else {
                let mut lit = 0usize;
                while i + lit < src.len() && lit < 128 {
                    let same = i + lit + 2 < src.len()
                        && src[i + lit] == src[i + lit + 1]
                        && src[i + lit] == src[i + lit + 2];
                    if same {
                        break;
                    }
                    lit += 1;
                }
                out.push((lit - 1) as u8);
                out.extend_from_slice(&src[i..i + lit]);
                i += lit;
            }
        }
        out
    }

    fn lzw_encode(src: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut bit_buf: u32 = 0;
        let mut bit_count: u32 = 0;
        let emit =
            |code: u32, width: u32, bit_buf: &mut u32, bit_count: &mut u32, out: &mut Vec<u8>| {
                *bit_buf = (*bit_buf << width) | code;
                *bit_count += width;
                while *bit_count >= 8 {
                    out.push(((*bit_buf >> (*bit_count - 8)) & 0xff) as u8);
                    *bit_count -= 8;
                }
                *bit_buf &= (1u32 << *bit_count) - 1;
            };
        let mut dict: std::collections::HashMap<Vec<u8>, u32> = std::collections::HashMap::new();
        let mut next: u32 = 258;
        let mut code_width: u32 = 9;
        for i in 0..256u32 {
            dict.insert(vec![i as u8], i);
        }
        emit(256, code_width, &mut bit_buf, &mut bit_count, &mut out);
        let mut cur: Vec<u8> = vec![*src.first().unwrap_or(&0)];
        for &b in src.iter().skip(1) {
            let mut cand = cur.clone();
            cand.push(b);
            if dict.contains_key(&cand) {
                cur = cand;
                continue;
            }
            emit(
                dict[&cur],
                code_width,
                &mut bit_buf,
                &mut bit_count,
                &mut out,
            );
            dict.insert(cand, next);
            next += 1;
            if next + 1 > (1u32 << code_width) && code_width < 12 {
                code_width += 1;
            }
            cur = vec![b];
        }
        emit(
            dict[&cur],
            code_width,
            &mut bit_buf,
            &mut bit_count,
            &mut out,
        );
        emit(257, code_width, &mut bit_buf, &mut bit_count, &mut out);
        if bit_count > 0 {
            out.push((bit_buf << (8 - bit_count)) as u8);
        }
        out
    }

    fn lzw_dictionary_overflow_stream(codes: usize) -> Vec<u8> {
        let mut out = Vec::new();
        let mut bit_buf: u32 = 0;
        let mut bit_count: u32 = 0;
        let mut next: u32 = 258;
        let mut code_width: u32 = 9;
        let emit =
            |code: u32, width: u32, bit_buf: &mut u32, bit_count: &mut u32, out: &mut Vec<u8>| {
                *bit_buf = (*bit_buf << width) | code;
                *bit_count += width;
                while *bit_count >= 8 {
                    out.push(((*bit_buf >> (*bit_count - 8)) & 0xff) as u8);
                    *bit_count -= 8;
                }
                *bit_buf &= (1u32 << *bit_count) - 1;
            };
        emit(0, code_width, &mut bit_buf, &mut bit_count, &mut out);
        for _ in 1..codes {
            next += 1;
            if next + 1 >= (1u32 << code_width) && code_width < 12 {
                code_width += 1;
            }
            emit(0, code_width, &mut bit_buf, &mut bit_count, &mut out);
        }
        if bit_count > 0 {
            out.push((bit_buf << (8 - bit_count)) as u8);
        }
        out
    }

    fn build(o: BuildOpts) -> Vec<u8> {
        let le = !o.big_endian;
        let compression = o.compression;
        let photometric = o.photometric.unwrap_or(if o.samples >= 3 { 2 } else { 1 });
        let predictor = o.predictor.unwrap_or(1);
        let strip = match compression {
            1 => o.rows.clone(),
            5 => lzw_encode(&o.rows),
            _ => pack_bits_encode(&o.rows),
        };
        let mut tags: Vec<(u16, u16, Vec<u32>)> = vec![
            (256, 4, vec![o.width]),
            (257, 4, vec![o.height]),
            (258, 3, vec![8; o.samples as usize]),
            (259, 3, vec![compression as u32]),
            (262, 3, vec![photometric as u32]),
            (273, 4, vec![0]),
            (277, 3, vec![o.samples as u32]),
            (278, 4, vec![o.height]),
            (279, 4, vec![strip.len() as u32]),
            (284, 3, vec![1]),
        ];
        if predictor != 1 {
            tags.push((317, 3, vec![predictor as u32]));
        }
        if o.samples == 4 {
            tags.push((338, 3, vec![2]));
        }
        let entry_count = tags.len();
        let ifd_start = 8usize;
        let ifd_bytes = 2 + entry_count * 12 + 4;
        let mut value_cursor = ifd_start + ifd_bytes;
        let mut out = vec![0u8; ifd_start + ifd_bytes + tags.len() * 8 + strip.len() + 16];
        let (b0, b1) = if le { (0x49, 0x49) } else { (0x4d, 0x4d) };
        out[0] = b0;
        out[1] = b1;
        let put16 = |out: &mut [u8], at: usize, v: u16, le: bool| {
            let b = if le { v.to_le_bytes() } else { v.to_be_bytes() };
            out[at..at + 2].copy_from_slice(&b);
        };
        let put32 = |out: &mut [u8], at: usize, v: u32, le: bool| {
            let b = if le { v.to_le_bytes() } else { v.to_be_bytes() };
            out[at..at + 4].copy_from_slice(&b);
        };
        put16(&mut out, 2, 42, le);
        put32(&mut out, 4, ifd_start as u32, le);
        put16(&mut out, ifd_start, entry_count as u16, le);
        let mut value_at: Vec<(usize, usize)> = Vec::new();
        for (i, (tag, typ, values)) in tags.iter().enumerate() {
            let base = ifd_start + 2 + i * 12;
            let size = if *typ == 3 { 2 } else { 4 };
            let total = size * values.len();
            put16(&mut out, base, *tag, le);
            put16(&mut out, base + 2, *typ, le);
            put32(&mut out, base + 4, values.len() as u32, le);
            if total <= 4 {
                for (k, v) in values.iter().enumerate() {
                    if size == 2 {
                        put16(&mut out, base + 8 + k * 2, *v as u16, le);
                    } else {
                        put32(&mut out, base + 8 + k * 4, *v, le);
                    }
                }
            } else {
                let at = value_cursor;
                value_cursor += total + total % 2;
                put32(&mut out, base + 8, at as u32, le);
                value_at.push((i, at));
            }
        }
        let strip_at = value_cursor;
        let off_idx = tags.iter().position(|(t, _, _)| *t == 273).unwrap();
        put32(
            &mut out,
            ifd_start + 2 + off_idx * 12 + 8,
            strip_at as u32,
            le,
        );
        put32(&mut out, ifd_start + 2 + entry_count * 12, 0, le);
        for (i, at) in value_at {
            let (_, typ, values) = &tags[i];
            let size = if *typ == 3 { 2 } else { 4 };
            for (k, v) in values.iter().enumerate() {
                if size == 2 {
                    put16(&mut out, at + k * 2, *v as u16, le);
                } else {
                    put32(&mut out, at + k * 4, *v, le);
                }
            }
        }
        out[strip_at..strip_at + strip.len()].copy_from_slice(&strip);
        out.truncate(strip_at + strip.len());
        out
    }

    fn rgb_rows(w: u32, h: u32) -> Vec<u8> {
        let mut out = vec![0u8; (w * h * 3) as usize];
        for y in 0..h {
            for x in 0..w {
                let p = ((y * w + x) * 3) as usize;
                out[p] = (x * 20) as u8;
                out[p + 1] = (y * 40) as u8;
                out[p + 2] = 128;
            }
        }
        out
    }

    fn at(img: &TiffImage, x: u32, y: u32) -> [u8; 4] {
        let p = ((y * img.width + x) * 4) as usize;
        [
            img.data[p],
            img.data[p + 1],
            img.data[p + 2],
            img.data[p + 3],
        ]
    }

    fn patch_u32(bytes: &mut [u8], tag: u16, field: usize, value: u32) {
        let le = bytes[0] == 0x49;
        let ifd = u32_at(bytes, 4, le) as usize;
        let n = u16_at(bytes, ifd, le) as usize;
        for i in 0..n {
            let base = ifd + 2 + i * 12;
            if u16_at(bytes, base, le) == tag {
                if field == 8 {
                    let b = if le {
                        value.to_le_bytes()
                    } else {
                        value.to_be_bytes()
                    };
                    bytes[base + 8..base + 12].copy_from_slice(&b);
                } else {
                    let b = if le {
                        value.to_le_bytes()
                    } else {
                        value.to_be_bytes()
                    };
                    bytes[base + 4..base + 8].copy_from_slice(&b);
                }
                return;
            }
        }
    }

    #[test]
    fn uncompressed_rgb_little_endian_decodes_exact_pixels() {
        let img = decode_tiff(&build(opts(4, 3, 3, rgb_rows(4, 3)))).unwrap();
        assert_eq!((img.width, img.height), (4, 3));
        assert_eq!(at(&img, 0, 0), [0, 0, 128, 255]);
        assert_eq!(at(&img, 3, 2), [60, 80, 128, 255]);
    }

    #[test]
    fn big_endian_byte_order_is_honoured() {
        let mut o = opts(2, 2, 3, rgb_rows(2, 2));
        o.big_endian = true;
        let img = decode_tiff(&build(o)).unwrap();
        assert_eq!(img.width, 2);
        assert_eq!(&at(&img, 1, 1)[..3], &[20, 40, 128]);
    }

    #[test]
    fn pack_bits_strips_decode_to_the_same_bytes() {
        let mut o = opts(6, 2, 3, vec![7u8; 6 * 2 * 3]);
        o.compression = 32773;
        let img = decode_tiff(&build(o)).unwrap();
        for i in 0..(6 * 2) {
            assert_eq!(img.data[i * 4], 7);
        }
    }

    #[test]
    fn lzw_strips_round_trip_through_the_encoder() {
        let w = 8;
        let h = 4;
        let mut rows = vec![0u8; (w * h * 3) as usize];
        for (i, v) in rows.iter_mut().enumerate() {
            *v = ((i * 11) & 0xff) as u8;
        }
        let mut o = opts(w, h, 3, rows.clone());
        o.compression = 5;
        let img = decode_tiff(&build(o)).unwrap();
        for i in 0..(w * h) as usize {
            assert_eq!(img.data[i * 4], rows[i * 3]);
            assert_eq!(img.data[i * 4 + 1], rows[i * 3 + 1]);
            assert_eq!(img.data[i * 4 + 2], rows[i * 3 + 2]);
        }
    }

    #[test]
    fn horizontal_predictor_2_is_undone() {
        let mut o = opts(3, 1, 1, vec![10, 10, 10]);
        o.predictor = Some(2);
        o.photometric = Some(1);
        let img = decode_tiff(&build(o)).unwrap();
        assert_eq!([0, 1, 2].map(|x| img.data[x * 4]), [10, 20, 30]);
    }

    #[test]
    fn white_is_zero_greyscale_is_inverted() {
        let mut o = opts(2, 1, 1, vec![0, 200]);
        o.photometric = Some(0);
        let img = decode_tiff(&build(o)).unwrap();
        assert_eq!(img.data[0], 255);
        assert_eq!(img.data[4], 55);
    }

    #[test]
    fn alpha_sample_becomes_layer_alpha() {
        let img = decode_tiff(&build(opts(1, 1, 4, vec![10, 20, 30, 40]))).unwrap();
        assert_eq!(img.data, vec![10, 20, 30, 40]);
    }

    #[test]
    fn unsupported_bit_depth_is_refused() {
        let mut bytes = build(opts(1, 1, 1, vec![0]));
        patch_u32(&mut bytes, 258, 8, 16);
        let err = decode_tiff(&bytes).unwrap_err();
        assert!(err.contains("8 bits per sample"), "{err}");
    }

    #[test]
    fn truncated_strip_is_refused() {
        let bytes = build(opts(2, 2, 1, vec![1, 2, 3, 4]));
        let err = decode_tiff(&bytes[..bytes.len() - 3]).unwrap_err();
        assert!(err.contains("strip past end"), "{err}");
    }

    #[test]
    fn lzw_and_packbits_reject_malformed_streams() {
        assert!(lzw_decode(&[], 8)
            .unwrap_err()
            .contains("wrong amount of data"));
        assert_eq!(pack_bits_decode(&[3, 1, 2], 8).len(), 8);
    }

    #[test]
    fn lzw_refuses_a_stream_that_grows_past_4096_entries() {
        let stream = lzw_dictionary_overflow_stream(4200);
        let err = lzw_decode(&stream, 5000).unwrap_err();
        assert!(err.contains("LZW dictionary overflow"), "{err}");
    }

    #[test]
    fn oversized_header_is_refused_before_allocation() {
        let mut patched = build(opts(2, 2, 3, rgb_rows(2, 2)));
        let le = patched[0] == 0x49;
        let mut done = false;
        for i in (0..patched.len().saturating_sub(3)).step_by(2) {
            if u32_at(&patched, i, le) == 2 {
                let b = 60000u32.to_le_bytes();
                patched[i..i + 4].copy_from_slice(&b);
                done = true;
                break;
            }
        }
        assert!(done);
        let err = decode_tiff(&patched).unwrap_err();
        assert!(
            err.contains("exceeds") || err.contains("pixel budget"),
            "{err}"
        );
    }

    #[test]
    fn absurd_sample_count_is_refused_before_allocation() {
        let mut bytes = build(opts(4, 4, 1, vec![128u8; 16]));
        patch_u32(&mut bytes, 277, 8, 65535);
        let err = decode_tiff(&bytes).unwrap_err();
        assert!(
            err.contains("sample count") || err.contains("too large"),
            "{err}"
        );
    }

    #[test]
    fn zero_count_samples_tag_cannot_switch_the_budget_off() {
        let mut bytes = build(opts(4, 4, 1, vec![128u8; 16]));
        patch_u32(&mut bytes, 277, 4, 0);
        let err = decode_tiff(&bytes).unwrap_err();
        assert!(err.contains("unsupported sample count undefined"), "{err}");
    }

    #[test]
    fn a_tag_count_cannot_become_an_unbounded_allocation() {
        let mut bytes = build(opts(1, 1, 1, vec![0]));
        patch_u32(&mut bytes, 258, 4, 240_000_000);
        let err = decode_tiff(&bytes).unwrap_err();
        assert!(err.contains("tag 258 has too many values"), "{err}");
    }

    #[test]
    fn strip_tables_are_bounded_by_the_image_height() {
        let mut bytes = build(opts(1, 1, 1, vec![0]));
        patch_u32(&mut bytes, 273, 4, 2);
        let err = decode_tiff(&bytes).unwrap_err();
        assert!(err.contains("tag 273 has too many values"), "{err}");
    }
}
