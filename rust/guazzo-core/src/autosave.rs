//! Crash-recovery snapshots, distinct from the user-facing `.guazzo.json` format.
//!
//! Port of `src/engine/autosave.ts`. v1 was one deflated JSON string. v2 keeps
//! metadata as JSON and pixels as binary tile records:
//!
//! `u8 version=2, "GZAS", u32 metadataByteLength, deflated metadata`
//! `repeat: u8 1, u32 tab, u32 flatLayer, u8 kind(0 pixels,1 mask),`
//! `u32 deflatedLength, deflated tile frames`
//! `u8 0xff end`
//!
//! A tile frame is `u16 tx, u16 ty, u32 byteLength, RGBA bytes`; the first
//! decompressed frame also starts with a `u32 tileCount`.

use std::io::{Read, Write};

use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;
use serde_json::{json, Value};

use crate::document::Document;
use crate::io::{deserialize_project, serialize_project_meta};
use crate::tile::{TileGrid, TILE_BYTES};

pub const AUTOSAVE_SNAPSHOT_VERSION: u8 = 2;
pub const AUTOSAVE_V1_SNAPSHOT_VERSION: u8 = 1;
pub const AUTOSAVE_IDLE_MS: i64 = 2_000;
pub const AUTOSAVE_MAX_WAIT_MS: i64 = 30_000;
pub const AUTOSAVE_TILES_PER_SLICE: usize = 8;
pub const AUTOSAVE_SLICE_BYTES: usize = AUTOSAVE_TILES_PER_SLICE * (8 + TILE_BYTES) + 4;
pub const MAX_AUTOSAVE_TILES: usize = 4096;
pub const MAX_TABS: usize = 32;

const MAGIC: [u8; 4] = [0x47, 0x5a, 0x41, 0x53]; // GZAS
const HEADER_BYTES: usize = 9;
const MAX_META_BYTES: usize = 16 * 1024 * 1024;
const MAX_COMPRESSED_RECORD_BYTES: usize = 512 * 1024 * 1024;

pub struct AutosaveTabInput<'a> {
    pub name: &'a str,
    pub doc: &'a Document,
}

pub struct AutosaveSnapshotInput<'a> {
    pub saved_at: i64,
    pub active: usize,
    pub tabs: &'a [AutosaveTabInput<'a>],
}

pub struct AutosaveRestoredTab {
    pub name: String,
    pub restored: Document,
    pub warnings: Vec<String>,
}

pub struct AutosaveRestoredSnapshot {
    pub saved_at: i64,
    pub active: usize,
    pub tabs: Vec<AutosaveRestoredTab>,
}

impl std::fmt::Debug for AutosaveRestoredSnapshot {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AutosaveRestoredSnapshot")
            .field("saved_at", &self.saved_at)
            .field("active", &self.active)
            .field("tabs", &self.tabs.len())
            .finish()
    }
}

fn zlib_compress(input: &[u8]) -> Result<Vec<u8>, String> {
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    enc.write_all(input)
        .map_err(|e| format!("autosave: compression failed ({e})"))?;
    enc.finish()
        .map_err(|e| format!("autosave: compression failed ({e})"))
}

fn inflate_bounded(input: &[u8], limit: usize, label: &str) -> Result<Vec<u8>, String> {
    let dec = ZlibDecoder::new(input);
    let mut out = Vec::new();
    dec.take(limit as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|e| format!("{label}: not a valid deflate stream ({e})"))?;
    if out.len() > limit {
        return Err(format!("{label}: inflates beyond its declared size"));
    }
    Ok(out)
}

fn read_u32(bytes: &[u8], at: usize) -> Option<u32> {
    let slice = bytes.get(at..at + 4)?;
    Some(u32::from_le_bytes(slice.try_into().ok()?))
}

fn read_u16(bytes: &[u8], at: usize) -> Option<u16> {
    let slice = bytes.get(at..at + 2)?;
    Some(u16::from_le_bytes(slice.try_into().ok()?))
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

/// v1 encoder, kept so old snapshots still decode.
pub fn encode_autosave_snapshot_v1(json: &str) -> Result<Vec<u8>, String> {
    let compressed = zlib_compress(json.as_bytes())?;
    let mut out = Vec::with_capacity(compressed.len() + 1);
    out.push(AUTOSAVE_V1_SNAPSHOT_VERSION);
    out.extend_from_slice(&compressed);
    Ok(out)
}

/// Read a v1 snapshot, or `None` when this is not a v1 file.
pub fn decode_autosave_snapshot_v1(bytes: &[u8]) -> Result<Option<String>, String> {
    if bytes.first().copied() != Some(AUTOSAVE_V1_SNAPSHOT_VERSION) {
        return Ok(None);
    }
    let plain = inflate_bounded(&bytes[1..], MAX_META_BYTES, "autosave")?;
    Ok(Some(String::from_utf8_lossy(&plain).into_owned()))
}

fn grid_tiles(grid: &TileGrid) -> Vec<(u16, u16)> {
    let mut tiles = Vec::new();
    grid.for_each_tile_ref(|_tile, tx, ty| {
        tiles.push((tx as u16, ty as u16));
    });
    tiles
}

fn encode_grid_stream(grid: &TileGrid, on_slice: &mut dyn FnMut(usize)) -> Result<Vec<u8>, String> {
    let tiles = grid_tiles(grid);
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    let mut index = 0usize;
    while index < tiles.len() {
        let end = (index + AUTOSAVE_TILES_PER_SLICE).min(tiles.len());
        let first = index == 0;
        let mut frame =
            Vec::with_capacity(if first { 4 } else { 0 } + (end - index) * (8 + TILE_BYTES));
        if first {
            push_u32(&mut frame, tiles.len() as u32);
        }
        for &(tx, ty) in &tiles[index..end] {
            let tile = grid
                .tile_ref(tx as i64, ty as i64)
                .ok_or_else(|| "autosave: tile disappeared while encoding".to_string())?;
            push_u16(&mut frame, tx);
            push_u16(&mut frame, ty);
            push_u32(&mut frame, TILE_BYTES as u32);
            frame.extend_from_slice(&tile.data[..]);
        }
        let frame_len = frame.len();
        enc.write_all(&frame)
            .map_err(|e| format!("autosave: compression failed ({e})"))?;
        on_slice(frame_len);
        index = end;
    }
    enc.finish()
        .map_err(|e| format!("autosave: compression failed ({e})"))
}

fn push_layer_record(
    out: &mut Vec<u8>,
    tab: usize,
    layer: usize,
    kind: u8,
    grid: &TileGrid,
    on_slice: &mut dyn FnMut(usize),
) -> Result<(), String> {
    let compressed = encode_grid_stream(grid, on_slice)?;
    if compressed.len() > MAX_COMPRESSED_RECORD_BYTES {
        return Err("autosave: one layer compressed beyond the snapshot limit".into());
    }
    out.push(1);
    push_u32(out, tab as u32);
    push_u32(out, layer as u32);
    out.push(kind);
    push_u32(out, compressed.len() as u32);
    out.extend_from_slice(&compressed);
    Ok(())
}

/// Encode metadata + per-layer binary records.
pub fn encode_autosave_snapshot_v2(
    snapshot: &AutosaveSnapshotInput<'_>,
    mut on_slice: impl FnMut(usize),
) -> Result<Vec<u8>, String> {
    let tabs: Vec<Value> = snapshot
        .tabs
        .iter()
        .map(|tab| {
            json!({
                "name": tab.name,
                "project": serialize_project_meta(tab.doc, tab.name),
            })
        })
        .collect();
    let meta = json!({
        "savedAt": snapshot.saved_at,
        "active": snapshot.active,
        "tabs": tabs,
    });
    let meta_text = serde_json::to_vec(&meta)
        .map_err(|e| format!("autosave: metadata is not serialisable ({e})"))?;
    if meta_text.len() > MAX_META_BYTES {
        return Err("autosave: snapshot metadata is too large".into());
    }
    let meta_compressed = zlib_compress(&meta_text)?;
    if meta_compressed.len() > MAX_META_BYTES {
        return Err("autosave: compressed snapshot metadata is too large".into());
    }

    let mut out = Vec::new();
    out.push(AUTOSAVE_SNAPSHOT_VERSION);
    out.extend_from_slice(&MAGIC);
    push_u32(&mut out, meta_compressed.len() as u32);
    out.extend_from_slice(&meta_compressed);
    on_slice(HEADER_BYTES + meta_compressed.len());

    for (tab_index, tab) in snapshot.tabs.iter().enumerate() {
        let ids = tab.doc.all_layers();
        for (layer_index, id) in ids.iter().enumerate() {
            let Some(layer) = tab.doc.find(*id) else {
                continue;
            };
            if layer.grid.allocated() > 0 {
                push_layer_record(
                    &mut out,
                    tab_index,
                    layer_index,
                    0,
                    &layer.grid,
                    &mut on_slice,
                )?;
            }
            if let Some(mask) = &layer.mask {
                if mask.allocated() > 0 {
                    push_layer_record(&mut out, tab_index, layer_index, 1, mask, &mut on_slice)?;
                }
            }
        }
    }
    out.push(0xff);
    Ok(out)
}

fn inflate_tile_record(input: &[u8]) -> Result<Vec<u8>, String> {
    let mut dec = ZlibDecoder::new(input);
    let mut head = [0u8; 4];
    dec.read_exact(&mut head)
        .map_err(|_| "autosave: truncated tile record".to_string())?;
    let count = u32::from_le_bytes(head);
    if count as usize > MAX_AUTOSAVE_TILES {
        return Err("autosave: tile record is too large".into());
    }
    let limit = 4 + count as usize * (8 + TILE_BYTES);
    let mut rest = Vec::new();
    dec.take((limit - 4) as u64 + 1)
        .read_to_end(&mut rest)
        .map_err(|e| format!("autosave: tile record is not a valid deflate stream ({e})"))?;
    if 4 + rest.len() > limit {
        return Err("autosave: tile record inflates beyond its declared size".into());
    }
    let mut out = Vec::with_capacity(4 + rest.len());
    out.extend_from_slice(&head);
    out.extend_from_slice(&rest);
    Ok(out)
}

fn apply_tile_record(
    payload: &[u8],
    grid: &mut TileGrid,
    spend_tile: &mut dyn FnMut() -> Result<(), String>,
) -> Result<(), String> {
    if payload.len() < 4 {
        return Err("autosave: truncated tile record".into());
    }
    let count = u32::from_le_bytes(payload[0..4].try_into().unwrap());
    if count as usize > MAX_AUTOSAVE_TILES {
        return Err("autosave: tile record is too large".into());
    }
    let mut at = 4usize;
    for _ in 0..count {
        if at + 8 > payload.len() {
            return Err("autosave: truncated tile frame".into());
        }
        let tx = read_u16(payload, at).unwrap();
        let ty = read_u16(payload, at + 2).unwrap();
        let length = read_u32(payload, at + 4).unwrap();
        at += 8;
        if length as usize != TILE_BYTES || at + length as usize > payload.len() {
            return Err("autosave: bad tile length".into());
        }
        if tx as u32 >= grid.cols() || ty as u32 >= grid.rows() {
            return Err("autosave: tile is outside the document".into());
        }
        spend_tile()?;
        let tile = grid
            .tile(tx as i64, ty as i64, true)
            .ok_or_else(|| "autosave: tile could not be allocated".to_string())?;
        tile.data
            .copy_from_slice(&payload[at..at + length as usize]);
        tile.version = tile.version.wrapping_add(1);
        at += length as usize;
    }
    if at != payload.len() {
        return Err("autosave: trailing bytes in tile record".into());
    }
    Ok(())
}

fn json_tile_count(value: &Value) -> usize {
    fn layer_count(layer: &Value) -> usize {
        let mut n = 0usize;
        if let Some(tiles) = layer.get("tiles").and_then(Value::as_array) {
            n += tiles.len();
        }
        if let Some(mask) = layer.get("mask") {
            if let Some(tiles) = mask.get("tiles").and_then(Value::as_array) {
                n += tiles.len();
            }
        }
        if let Some(children) = layer.get("children").and_then(Value::as_array) {
            n += children.iter().map(layer_count).sum::<usize>();
        }
        n
    }
    value
        .get("layers")
        .and_then(Value::as_array)
        .map(|layers| layers.iter().map(layer_count).sum())
        .unwrap_or(0)
}

/// Decode a v2 snapshot. Returns `None` when the bytes are not v2; corrupt v2
/// data returns a descriptive error rather than a usable snapshot.
pub fn decode_autosave_snapshot_v2(
    bytes: &[u8],
) -> Result<Option<AutosaveRestoredSnapshot>, String> {
    if bytes.first().copied() != Some(AUTOSAVE_SNAPSHOT_VERSION) {
        return Ok(None);
    }
    if bytes.len() < HEADER_BYTES || bytes[1..5] != MAGIC[..] {
        return Err("autosave: snapshot header is damaged — not restored".into());
    }
    let meta_length =
        read_u32(bytes, 5).ok_or("autosave: snapshot metadata is damaged — not restored")? as usize;
    if meta_length > MAX_META_BYTES || HEADER_BYTES + meta_length > bytes.len() {
        return Err("autosave: snapshot metadata is damaged — not restored".into());
    }
    let meta_end = HEADER_BYTES + meta_length;
    let meta_plain = inflate_bounded(&bytes[HEADER_BYTES..meta_end], MAX_META_BYTES, "autosave")?;
    let raw: Value = serde_json::from_slice(&meta_plain)
        .map_err(|_| "autosave: snapshot metadata is not valid JSON — not restored".to_string())?;
    if !raw.is_object() {
        return Err("autosave: snapshot metadata is damaged — not restored".into());
    }
    let saved_at = raw
        .get("savedAt")
        .and_then(Value::as_i64)
        .ok_or("autosave: snapshot metadata is incomplete — not restored")?;
    let meta_tabs = raw
        .get("tabs")
        .and_then(Value::as_array)
        .ok_or("autosave: snapshot metadata is incomplete — not restored")?;
    if meta_tabs.len() > MAX_TABS {
        return Err("autosave: snapshot has too many tabs — not restored".into());
    }
    let mut total_tiles = 0usize;
    for tab in meta_tabs {
        let project = tab
            .get("project")
            .ok_or("autosave: snapshot tab is damaged — not restored")?;
        total_tiles += json_tile_count(project);
    }
    if total_tiles > MAX_AUTOSAVE_TILES {
        return Err(format!(
            "autosave: snapshot needs more than {MAX_AUTOSAVE_TILES} tiles — not restored"
        ));
    }

    let mut tabs: Vec<AutosaveRestoredTab> = Vec::new();
    for value in meta_tabs {
        if !value.is_object() {
            return Err("autosave: snapshot tab is damaged — not restored".into());
        }
        let name = value
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("Restored")
            .to_string();
        let project = value
            .get("project")
            .ok_or("autosave: snapshot tab is damaged — not restored")?;
        let loaded = deserialize_project(project)?;
        tabs.push(AutosaveRestoredTab {
            name,
            restored: loaded.doc,
            warnings: loaded.warnings,
        });
    }

    let mut at = meta_end;
    let mut saw_end = false;
    let mut budgeted = 0usize;
    while at < bytes.len() {
        let kind = bytes[at];
        at += 1;
        if kind == 0xff {
            saw_end = true;
            break;
        }
        if kind != 1 {
            return Err("autosave: unknown record in snapshot — not restored".into());
        }
        if at + 13 > bytes.len() {
            return Err("autosave: truncated layer record".into());
        }
        let tab_index = read_u32(bytes, at).unwrap() as usize;
        let layer_index = read_u32(bytes, at + 4).unwrap() as usize;
        let tile_kind = bytes[at + 8];
        let compressed_length = read_u32(bytes, at + 9).unwrap() as usize;
        at += 13;
        if tile_kind != 0 && tile_kind != 1 {
            return Err("autosave: bad layer record kind".into());
        }
        if compressed_length == 0 || compressed_length > MAX_COMPRESSED_RECORD_BYTES {
            return Err("autosave: bad layer record size".into());
        }
        if at + compressed_length > bytes.len() {
            return Err("autosave: truncated layer record payload".into());
        }
        let Some(tab) = tabs.get_mut(tab_index) else {
            return Err("autosave: layer record points outside the document".into());
        };
        let ids = tab.restored.all_layers();
        let Some(&layer_id) = ids.get(layer_index) else {
            return Err("autosave: layer record points outside the document".into());
        };
        let payload = inflate_tile_record(&bytes[at..at + compressed_length])?;
        at += compressed_length;
        let mut spend = || -> Result<(), String> {
            budgeted += 1;
            if budgeted > MAX_AUTOSAVE_TILES {
                return Err(format!(
                    "autosave: snapshot needs more than {MAX_AUTOSAVE_TILES} tiles — not restored"
                ));
            }
            Ok(())
        };
        if tile_kind == 0 {
            let Some(layer) = tab.restored.find_mut(layer_id) else {
                return Err("autosave: layer record points outside the document".into());
            };
            apply_tile_record(&payload, &mut layer.grid, &mut spend)?;
        } else {
            let Some(mask) = tab.restored.attach_mask(layer_id) else {
                return Err("autosave: layer record points outside the document".into());
            };
            apply_tile_record(&payload, mask, &mut spend)?;
        }
    }
    if !saw_end {
        return Err("autosave: snapshot is missing its end marker".into());
    }
    if at != bytes.len() {
        return Err("autosave: trailing bytes after snapshot end".into());
    }
    let active = raw
        .get("active")
        .and_then(Value::as_u64)
        .map(|n| n as usize)
        .filter(|n| *n < tabs.len())
        .unwrap_or(0);
    Ok(Some(AutosaveRestoredSnapshot {
        saved_at,
        active,
        tabs,
    }))
}

/// Idle debounce with a hard ceiling, expressed as a pure state machine.
///
/// The native shell owns the timer; this type decides *when* it should fire.
#[derive(Debug, Default)]
pub struct AutosaveScheduler {
    first_edit_at: Option<i64>,
    last_edit_at: i64,
    in_flight: bool,
    pending: bool,
}

impl AutosaveScheduler {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn note_edit(&mut self, now: i64) {
        if self.first_edit_at.is_none() {
            self.first_edit_at = Some(now);
        }
        self.last_edit_at = now;
    }

    pub fn retry_after(&mut self, now: i64, ms: i64) -> i64 {
        self.first_edit_at = None;
        self.last_edit_at = 0;
        self.pending = false;
        now + ms.max(0)
    }

    pub fn next_at(&self) -> Option<i64> {
        let first = self.first_edit_at?;
        let idle = self.last_edit_at + AUTOSAVE_IDLE_MS;
        let cap = first + AUTOSAVE_MAX_WAIT_MS;
        Some(idle.min(cap))
    }

    /// Begin a write when the clock has reached `next_at`.
    pub fn fire(&mut self, now: i64) -> bool {
        if self.in_flight {
            self.pending = true;
            return false;
        }
        match self.next_at() {
            Some(at) if now >= at => {
                self.in_flight = true;
                self.first_edit_at = if self.last_edit_at == now {
                    Some(now)
                } else {
                    None
                };
                self.last_edit_at = 0;
                true
            }
            _ => false,
        }
    }

    /// Finish a write and return the next deadline when another edit arrived
    /// while it was in flight.
    pub fn finish(&mut self) -> Option<i64> {
        self.in_flight = false;
        if self.pending {
            self.pending = false;
            if self.first_edit_at.is_some() {
                return self.next_at();
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::Document;

    fn filled(size: i64, layers: usize) -> Document {
        let mut doc = Document::new(size, size).unwrap();
        for i in 0..layers {
            let id = doc.add_layer(&format!("L{i}"));
            if let Some(layer) = doc.find_mut(id) {
                layer.grid.fill_rect(
                    0,
                    0,
                    size,
                    size,
                    [
                        20 + i as u8 * 25,
                        60 + i as u8 * 10,
                        200 - i as u8 * 15,
                        255,
                    ],
                );
            }
        }
        doc
    }

    fn hash(doc: &Document) -> u64 {
        let mut h = 0xcbf29ce484222325u64;
        for id in doc.all_layers() {
            let Some(layer) = doc.find(id) else { continue };
            for byte in layer.name.as_bytes() {
                h ^= *byte as u64;
                h = h.wrapping_mul(0x100000001b3);
            }
            layer.grid.for_each_tile_ref(|tile, _, _| {
                for byte in tile.data.iter().step_by(97) {
                    h ^= *byte as u64;
                    h = h.wrapping_mul(0x100000001b3);
                }
            });
        }
        h
    }

    #[test]
    fn v1_roundtrips_and_does_not_read_v2() {
        let json = "{\"savedAt\":1,\"tabs\":[]}";
        let v1 = encode_autosave_snapshot_v1(json).unwrap();
        assert_eq!(
            decode_autosave_snapshot_v1(&v1).unwrap().as_deref(),
            Some(json)
        );
        let doc = filled(64, 1);
        let v2 = encode_autosave_snapshot_v2(
            &AutosaveSnapshotInput {
                saved_at: 2,
                active: 0,
                tabs: &[AutosaveTabInput {
                    name: "small",
                    doc: &doc,
                }],
            },
            |_| {},
        )
        .unwrap();
        assert!(decode_autosave_snapshot_v1(&v2).unwrap().is_none());
        assert!(decode_autosave_snapshot_v2(&v1).unwrap().is_none());
    }

    #[test]
    fn v2_roundtrips_pixels_and_layers() {
        let doc = filled(256, 3);
        let before = hash(&doc);
        let bytes = encode_autosave_snapshot_v2(
            &AutosaveSnapshotInput {
                saved_at: 123,
                active: 0,
                tabs: &[AutosaveTabInput {
                    name: "tree",
                    doc: &doc,
                }],
            },
            |_| {},
        )
        .unwrap();
        let restored = decode_autosave_snapshot_v2(&bytes).unwrap().unwrap();
        assert_eq!(restored.tabs.len(), 1);
        assert_eq!(restored.tabs[0].restored.all_layers().len(), 3);
        assert_eq!(hash(&restored.tabs[0].restored), before);
    }

    #[test]
    fn v2_roundtrips_masks_and_polarity() {
        let mut doc = Document::new(256, 256).unwrap();
        let id = doc.add_layer("Masked");
        if let Some(layer) = doc.find_mut(id) {
            layer.grid.fill_rect(0, 0, 256, 256, [200, 100, 50, 255]);
        }
        if let Some(mask) = doc.attach_mask(id) {
            mask.fill_rect(0, 0, 256, 256, [128, 0, 0, 255]);
        }
        doc.find_mut(id).unwrap().mask_hide = Some(true);
        let bytes = encode_autosave_snapshot_v2(
            &AutosaveSnapshotInput {
                saved_at: 1,
                active: 0,
                tabs: &[AutosaveTabInput {
                    name: "m",
                    doc: &doc,
                }],
            },
            |_| {},
        )
        .unwrap();
        let restored = decode_autosave_snapshot_v2(&bytes).unwrap().unwrap();
        let layer = &restored.tabs[0].restored.layers[0];
        assert_eq!(layer.mask_hide, Some(true));
        assert!(layer.mask.as_ref().unwrap().allocated() > 0);
    }

    #[test]
    fn damaged_header_is_refused() {
        let doc = filled(64, 1);
        let mut bytes = encode_autosave_snapshot_v2(
            &AutosaveSnapshotInput {
                saved_at: 1,
                active: 0,
                tabs: &[AutosaveTabInput {
                    name: "x",
                    doc: &doc,
                }],
            },
            |_| {},
        )
        .unwrap();
        bytes[1] = 0;
        let err = decode_autosave_snapshot_v2(&bytes).unwrap_err();
        assert!(err.contains("header is damaged"), "{err}");
    }

    #[test]
    fn tile_bomb_fails_on_declared_size() {
        let mut bomb = vec![0u8; 8 * 1024 * 1024];
        bomb[0..4].copy_from_slice(&1u32.to_le_bytes());
        let compressed = zlib_compress(&bomb).unwrap();
        let err = inflate_tile_record(&compressed).unwrap_err();
        assert!(err.contains("inflates beyond its declared size"), "{err}");
    }

    #[test]
    fn scheduler_idle_and_ceiling() {
        let mut s = AutosaveScheduler::new();
        s.note_edit(0);
        assert_eq!(s.next_at(), Some(AUTOSAVE_IDLE_MS));
        s.note_edit(1_000);
        assert_eq!(s.next_at(), Some(3_000));
        assert!(!s.fire(2_999));
        assert!(s.fire(3_000));
        assert!(s.finish().is_none());

        let mut s = AutosaveScheduler::new();
        for second in 0..60 {
            s.note_edit(second * 1_000);
        }
        assert_eq!(s.next_at(), Some(AUTOSAVE_MAX_WAIT_MS));
    }
}
