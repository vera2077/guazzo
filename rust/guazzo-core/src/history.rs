//! Hybrid undo/redo: command entries plus dirty-tile raster snapshots.
//!
//! Port of `src/engine/history.ts`. Entries take `&mut Document` when they
//! replay, so history owns no document reference.

use crate::document::{Document, Layer, LayerId};
use crate::tile::{Tile, TileGrid};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

pub const MAX_HISTORY_BYTES: u64 = 512 * 1024 * 1024;
#[cfg(test)]
const META_BYTES: u64 = 1024;

type Replay = Box<dyn FnMut(&mut Document)>;

pub struct HistoryEntry {
    pub label: String,
    pub bytes: u64,
    pub undo: Replay,
    pub redo: Replay,
}

impl std::fmt::Debug for HistoryEntry {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HistoryEntry")
            .field("label", &self.label)
            .field("bytes", &self.bytes)
            .finish_non_exhaustive()
    }
}

pub struct History {
    entries: Vec<HistoryEntry>,
    index: usize,
    total_bytes: u64,
    edits: u64,
    pub limit: usize,
    pub max_bytes: u64,
}

impl Default for History {
    fn default() -> Self {
        Self::new(100, MAX_HISTORY_BYTES)
    }
}

impl History {
    pub fn new(limit: usize, max_bytes: u64) -> Self {
        Self {
            entries: Vec::new(),
            index: 0,
            total_bytes: 0,
            edits: 0,
            limit: limit.max(1),
            max_bytes: max_bytes.max(1),
        }
    }

    pub fn bytes(&self) -> u64 {
        self.total_bytes
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.index = 0;
        self.total_bytes = 0;
    }

    pub fn can_undo(&self) -> bool {
        self.index > 0
    }

    pub fn can_redo(&self) -> bool {
        self.index < self.entries.len()
    }

    pub fn position(&self) -> usize {
        self.index
    }

    pub fn labels(&self) -> Vec<String> {
        self.entries.iter().map(|e| e.label.clone()).collect()
    }

    pub fn edit_epoch(&self) -> u64 {
        self.edits
    }

    /// Record an entry; the caller has already applied the mutation.
    pub fn push(&mut self, entry: HistoryEntry) {
        self.edits += 1;
        while self.entries.len() > self.index {
            let gone = self.entries.pop().expect("index is in range");
            self.total_bytes -= gone.bytes;
        }
        self.total_bytes += entry.bytes;
        self.entries.push(entry);
        self.index += 1;
        while self.entries.len() > self.limit
            || (self.total_bytes > self.max_bytes && self.entries.len() > 1)
        {
            let gone = self.entries.remove(0);
            self.total_bytes -= gone.bytes;
            self.index -= 1;
        }
    }

    pub fn undo(&mut self, doc: &mut Document) -> bool {
        if self.index == 0 {
            return false;
        }
        self.index -= 1;
        (self.entries[self.index].undo)(doc);
        true
    }

    pub fn redo(&mut self, doc: &mut Document) -> bool {
        if self.index >= self.entries.len() {
            return false;
        }
        (self.entries[self.index].redo)(doc);
        self.index += 1;
        true
    }

    pub fn jump_to(&mut self, target: usize, doc: &mut Document) {
        let target = target.min(self.entries.len());
        while self.index > target && self.undo(doc) {}
        while self.index < target && self.redo(doc) {}
    }
}

/// A layer's position in its parent's child list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LayerSpot {
    pub parent: Option<LayerId>,
    pub index: usize,
}

fn layer_bytes(layer: &Layer) -> u64 {
    let mut n = layer.grid.allocated() as u64 * crate::tile::TILE_BYTES as u64;
    if let Some(mask) = layer.mask.as_ref() {
        n += mask.allocated() as u64 * crate::tile::TILE_BYTES as u64;
    }
    for kid in &layer.children {
        n += layer_bytes(kid);
    }
    n
}

/// Add-layer command: the layer is in the document when this is created.
pub fn layer_add_command(layer: &Layer, spot: LayerSpot) -> HistoryEntry {
    let id = layer.id;
    let bytes = layer_bytes(layer);
    let slot: Rc<RefCell<Option<Layer>>> = Rc::new(RefCell::new(None));
    let undo_slot = Rc::clone(&slot);
    let redo_slot = Rc::clone(&slot);
    HistoryEntry {
        label: format!("Add {}", layer.name),
        bytes,
        undo: Box::new(move |doc| {
            *undo_slot.borrow_mut() = doc.remove_layer_from(spot.parent, id);
        }),
        redo: Box::new(move |doc| {
            if let Some(layer) = redo_slot.borrow_mut().take() {
                let _ = doc.insert_layer(spot.parent, layer, spot.index as i64);
            }
        }),
    }
}

/// Remove-layer command: the layer has already been detached when created.
pub fn layer_remove_command(layer: Layer, spot: LayerSpot) -> HistoryEntry {
    let label = format!("Delete {}", layer.name);
    let bytes = layer_bytes(&layer);
    let id = layer.id;
    let slot: Rc<RefCell<Option<Layer>>> = Rc::new(RefCell::new(Some(layer)));
    let undo_slot = Rc::clone(&slot);
    let redo_slot = Rc::clone(&slot);
    HistoryEntry {
        label,
        bytes,
        undo: Box::new(move |doc| {
            if let Some(layer) = undo_slot.borrow_mut().take() {
                let _ = doc.insert_layer(spot.parent, layer, spot.index as i64);
            }
        }),
        redo: Box::new(move |doc| {
            *redo_slot.borrow_mut() = doc.remove_layer_from(spot.parent, id);
        }),
    }
}

/// Reorder command; both spots are the state BEFORE the move (`from`) and
/// AFTER it (`to`).
pub fn layer_move_command(layer: &Layer, from: LayerSpot, to: LayerSpot) -> HistoryEntry {
    let id = layer.id;
    HistoryEntry {
        label: format!("Reorder {}", layer.name),
        bytes: 0,
        undo: Box::new(move |doc| {
            if let Some(layer) = doc.remove_layer_from(to.parent, id) {
                let _ = doc.insert_layer(from.parent, layer, from.index as i64);
            }
        }),
        redo: Box::new(move |doc| {
            if let Some(layer) = doc.remove_layer_from(from.parent, id) {
                let _ = doc.insert_layer(to.parent, layer, to.index as i64);
            }
        }),
    }
}

/// Tile key → exact bytes. Mirrors the JS `Map<number, Uint8ClampedArray>`.
pub type TileImages = HashMap<u64, Vec<u8>>;

fn tile_key(tx: i64, ty: i64) -> u64 {
    ((ty as u64) << 16) | (tx as u64 & 0xffff)
}

fn key_x(k: u64) -> i64 {
    (k & 0xffff) as i64
}

fn key_y(k: u64) -> i64 {
    (k >> 16) as i64
}

pub fn capture_tiles(grid: &TileGrid) -> TileImages {
    let mut out = HashMap::new();
    grid.for_each_tile_ref(|tile, tx, ty| {
        out.insert(tile_key(tx, ty), tile.data.to_vec());
    });
    out
}

pub fn capture_tiles_in(grid: &TileGrid, x: i64, y: i64, w: i64, h: i64) -> TileImages {
    let mut out = HashMap::new();
    grid.for_each_tile_in_rect_ref(x, y, w, h, |tile, r| {
        out.insert(
            tile_key(r.bx / crate::TILE as i64, r.by / crate::TILE as i64),
            tile.data.to_vec(),
        );
    });
    out
}

fn restore(grid: &mut TileGrid, images: &TileImages) {
    for (&k, data) in images {
        if let Some(tile) = grid.tile(key_x(k), key_y(k), true) {
            tile.data.copy_from_slice(data);
            tile.version = tile.version.wrapping_add(1);
        }
    }
}

/// Which grid a snapshot command restores.
#[derive(Debug, Clone, Copy)]
pub enum SnapshotTarget {
    Layer(LayerId),
    Mask(LayerId),
}

fn grid_mut(doc: &mut Document, target: SnapshotTarget) -> Option<&mut TileGrid> {
    match target {
        SnapshotTarget::Layer(id) => Some(&mut doc.find_mut(id)?.grid),
        SnapshotTarget::Mask(id) => doc.find_mut(id)?.mask.as_mut(),
    }
}

/// Entry from an already-captured before-state plus the grid as it is now.
pub fn snapshot_command(
    target: SnapshotTarget,
    label: &str,
    before: TileImages,
    current: &TileGrid,
    rect: Option<(i64, i64, i64, i64)>,
    neutral: u8,
) -> Option<HistoryEntry> {
    let after = match rect {
        Some((x, y, w, h)) => capture_tiles_in(current, x, y, w, h),
        None => capture_tiles(current),
    };
    if before.is_empty() && after.is_empty() {
        return None;
    }
    let mut keys: HashSet<u64> = before.keys().copied().collect();
    keys.extend(after.keys().copied());
    let bytes = before.values().map(|v| v.len() as u64).sum::<u64>()
        + after.values().map(|v| v.len() as u64).sum::<u64>();
    let undo_keys: Vec<u64> = keys.iter().copied().collect();
    let before_undo = before.clone();
    let after_redo = after.clone();
    let label = label.to_string();
    Some(HistoryEntry {
        label: label.clone(),
        bytes,
        undo: Box::new(move |doc| {
            let Some(grid) = grid_mut(doc, target) else {
                return;
            };
            for &k in &undo_keys {
                if before_undo.contains_key(&k) {
                    continue;
                }
                if let Some(tile) = grid.tile(key_x(k), key_y(k), false) {
                    tile.data.fill(neutral);
                    tile.version = tile.version.wrapping_add(1);
                }
            }
            restore(grid, &before_undo);
        }),
        redo: Box::new(move |doc| {
            if let Some(grid) = grid_mut(doc, target) {
                restore(grid, &after_redo);
            }
        }),
    })
}

/// A paint stroke's dirty tiles: before-images captured on first touch.
pub struct StrokeSession {
    snaps: HashMap<u64, (i64, i64, Vec<u8>)>,
}

impl Default for StrokeSession {
    fn default() -> Self {
        Self::new()
    }
}

impl StrokeSession {
    pub fn new() -> Self {
        Self {
            snaps: HashMap::new(),
        }
    }

    /// Call immediately before the first mutation of `(tx,ty)` in this stroke.
    pub fn note_tile(&mut self, tx: i64, ty: i64, tile: &Tile) {
        self.snaps
            .entry(tile_key(tx, ty))
            .or_insert_with(|| (tx, ty, tile.data.to_vec()));
    }

    /// Capture after-images and produce one undoable entry.
    pub fn finish(
        &self,
        target: SnapshotTarget,
        grid: &TileGrid,
        label: &str,
    ) -> Option<HistoryEntry> {
        if self.snaps.is_empty() {
            return None;
        }
        let mut before = TileImages::new();
        let mut after = TileImages::new();
        for (&k, (tx, ty, data)) in &self.snaps {
            let tile = grid.tile_ref(*tx, *ty)?;
            before.insert(k, data.clone());
            after.insert(k, tile.data.to_vec());
        }
        let bytes = before.values().map(|v| v.len() as u64).sum::<u64>()
            + after.values().map(|v| v.len() as u64).sum::<u64>();
        let undo_before = before.clone();
        let redo_after = after.clone();
        Some(HistoryEntry {
            label: label.to_string(),
            bytes,
            undo: Box::new(move |doc| {
                if let Some(grid) = grid_mut(doc, target) {
                    restore(grid, &undo_before);
                }
            }),
            redo: Box::new(move |doc| {
                if let Some(grid) = grid_mut(doc, target) {
                    restore(grid, &redo_after);
                }
            }),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc() -> Document {
        Document::new(64, 64).unwrap()
    }

    #[test]
    fn push_undo_redo_and_redo_tail() {
        let mut d = doc();
        let mut h = History::new(10, MAX_HISTORY_BYTES);
        let mut v = 0;
        let mut mk = |delta: i64, label: &str| {
            v += delta;
            HistoryEntry {
                label: label.into(),
                bytes: META_BYTES,
                undo: Box::new(move |_| {}),
                redo: Box::new(move |_| {}),
            }
        };
        h.push(mk(1, "a"));
        h.push(mk(2, "b"));
        h.push(mk(3, "c"));
        assert_eq!(h.position(), 3);
        assert_eq!(h.labels(), ["a", "b", "c"]);
        assert!(h.undo(&mut d));
        assert_eq!(h.position(), 2);
        h.push(mk(9, "d"));
        assert_eq!(h.labels(), ["a", "b", "d"]);
        assert!(!h.can_redo());
    }

    #[test]
    fn limit_evicts_oldest() {
        let mut d = doc();
        let mut h = History::new(2, MAX_HISTORY_BYTES);
        for n in 0..3 {
            h.push(HistoryEntry {
                label: format!("e{n}"),
                bytes: 0,
                undo: Box::new(|_| {}),
                redo: Box::new(|_| {}),
            });
        }
        assert_eq!(h.labels(), ["e1", "e2"]);
        assert_eq!(h.position(), 2);
        assert!(h.undo(&mut d));
        assert!(h.undo(&mut d));
        assert!(!h.undo(&mut d));
    }

    #[test]
    fn jump_walks_both_directions() {
        let mut d = doc();
        let mut h = History::new(10, MAX_HISTORY_BYTES);
        for n in 0..3 {
            h.push(HistoryEntry {
                label: format!("e{n}"),
                bytes: 0,
                undo: Box::new(|_| {}),
                redo: Box::new(|_| {}),
            });
        }
        h.jump_to(1, &mut d);
        assert_eq!(h.position(), 1);
        h.jump_to(3, &mut d);
        assert_eq!(h.position(), 3);
        h.jump_to(0, &mut d);
        assert!(!h.can_undo());
    }

    #[test]
    fn add_and_remove_round_trip() {
        let mut d = doc();
        d.add_background("Background");
        let l1 = d.add_layer("Layer 1");
        let mut h = History::new(10, MAX_HISTORY_BYTES);

        let l2 = d.add_layer("Layer 2");
        let layer2 = d.find(l2).unwrap();
        h.push(layer_add_command(
            layer2,
            LayerSpot {
                parent: None,
                index: 2,
            },
        ));
        assert_eq!(d.layers.len(), 3);
        assert!(h.undo(&mut d));
        assert_eq!(
            d.layers.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(),
            ["Background", "Layer 1"]
        );
        assert!(h.redo(&mut d));
        assert_eq!(d.layers.len(), 3);

        let at = d.layers.iter().position(|l| l.id == l1).unwrap();
        let removed = d.remove_layer(l1).unwrap();
        h.push(layer_remove_command(
            removed,
            LayerSpot {
                parent: None,
                index: at,
            },
        ));
        assert_eq!(d.layers.len(), 2);
        assert!(h.undo(&mut d));
        assert_eq!(d.layers[at].id, l1);
        assert!(h.redo(&mut d));
        assert_eq!(d.layers.len(), 2);
    }

    #[test]
    fn move_round_trip() {
        let mut d = doc();
        d.add_layer("A");
        d.add_layer("B");
        let c = d.add_layer("C");
        let mut h = History::new(10, MAX_HISTORY_BYTES);
        let from = 2;
        d.move_layer_to(None, c, from, None, 0).unwrap();
        h.push(layer_move_command(
            d.find(c).unwrap(),
            LayerSpot {
                parent: None,
                index: from as usize,
            },
            LayerSpot {
                parent: None,
                index: 0,
            },
        ));
        assert_eq!(d.layers[0].name, "C");
        assert!(h.undo(&mut d));
        assert_eq!(
            d.layers.iter().map(|l| l.name.as_str()).collect::<Vec<_>>(),
            ["A", "B", "C"]
        );
        assert!(h.redo(&mut d));
        assert_eq!(d.layers[0].name, "C");
    }

    #[test]
    fn stroke_snapshot_restores_exactly() {
        let mut d = doc();
        let id = d.add_layer("L");
        let mut session = StrokeSession::new();
        {
            let layer = d.find_mut(id).unwrap();
            let tile = layer.grid.tile(0, 0, true).unwrap();
            session.note_tile(0, 0, tile);
            tile.data[0] = 200;
            tile.data[3] = 255;
        }
        let layer = d.find(id).unwrap();
        let entry = session
            .finish(SnapshotTarget::Layer(id), &layer.grid, "Paint")
            .unwrap();
        let mut h = History::new(10, MAX_HISTORY_BYTES);
        h.push(entry);
        assert_eq!(d.find(id).unwrap().grid.pixel(0, 0), Some([200, 0, 0, 255]));
        assert!(h.undo(&mut d));
        assert_eq!(d.find(id).unwrap().grid.pixel(0, 0), Some([0, 0, 0, 0]));
        assert!(h.redo(&mut d));
        assert_eq!(d.find(id).unwrap().grid.pixel(0, 0), Some([200, 0, 0, 255]));
    }

    #[test]
    fn neutral_restore_hides_newly_allocated_tiles() {
        let mut d = doc();
        let id = d.add_layer("Mask");
        let mask = d.attach_mask(id).unwrap();
        let before = capture_tiles(mask);
        mask.fill_rect(0, 0, 64, 64, [255, 0, 0, 0]);
        let entry =
            snapshot_command(SnapshotTarget::Mask(id), "Hide", before, mask, None, 255).unwrap();
        let mut h = History::new(10, MAX_HISTORY_BYTES);
        h.push(entry);
        assert!(h.undo(&mut d));
        assert_eq!(
            d.find(id)
                .unwrap()
                .mask
                .as_ref()
                .unwrap()
                .pixel(0, 0)
                .unwrap()[0],
            255
        );
    }
}
