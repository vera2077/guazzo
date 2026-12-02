const assert = require('node:assert/strict');
const { Engine } = require('./pkg/guazzo_wasm.js');

const e = new Engine(8, 8);
assert.equal(e.width(), 8);
assert.equal(e.height(), 8);
assert.equal(e.layer_count(), 1);
const out = new Uint8Array(8 * 8 * 4);
assert.equal(e.composite_into(out), out.length);
assert.deepEqual([...out.slice(0, 4)], [255, 255, 255, 255]);
const id = e.active_layer();
e.fill_rect(id, 2, 2, 1, 1, [255, 0, 0, 255]);
e.composite_into(out);
const o = (2 * 8 + 2) * 4;
assert.deepEqual([...out.slice(o, o + 4)], [255, 0, 0, 255]);
assert.equal(e.undo(), true);
e.composite_into(out);
assert.deepEqual([...out.slice(o, o + 4)], [255, 255, 255, 255]);
assert.equal(e.redo(), true);
e.composite_into(out);
assert.deepEqual([...out.slice(o, o + 4)], [255, 0, 0, 255]);
assert.match(e.project_json('Smoke'), /guazzo-project/);
assert.match(e.history_labels(), /Fill/);
const loaded = Engine.from_project_json(e.project_json('Smoke'));
loaded.composite_into(out);
assert.deepEqual([...out.slice(o, o + 4)], [255, 0, 0, 255]);
loaded.free();

// Flatten through the Rust engine: two layers collapse to one and the
// composite survives byte-for-byte.
e.add_layer('top');
const top = e.active_layer();
e.fill_rect(top, 4, 4, 1, 1, [0, 0, 255, 255]);
e.flatten();
assert.equal(e.layer_count(), 1);
e.composite_into(out);
assert.deepEqual([...out.slice(o, o + 4)], [255, 0, 0, 255]);
const b = (4 * 8 + 4) * 4;
assert.deepEqual([...out.slice(b, b + 4)], [0, 0, 255, 255]);
assert.match(e.project_json('Flat'), /Flattened/);
e.free();

// Merge Down through the Rust engine: the active layer composites into the
// layer below, the active layer disappears, and the engine history can undo it.
const m = new Engine(8, 8);
m.add_layer('top');
const mtop = m.active_layer();
m.fill_rect(mtop, 1, 1, 1, 1, [0, 0, 255, 255]);
assert.equal(m.layer_count(), 2);
const below = m.merge_down();
assert.equal(below, m.active_layer());
assert.equal(m.layer_count(), 1);
m.composite_into(out);
const mo = (1 * 8 + 1) * 4;
assert.deepEqual([...out.slice(mo, mo + 4)], [0, 0, 255, 255]);
assert.equal(m.undo(), true);
assert.equal(m.layer_count(), 2);
assert.equal(m.redo(), true);
assert.equal(m.layer_count(), 1);
m.free();

// Merge the active layer even when it is not the top layer: the browser's
// project JSON does not carry the active id, so the adapter restores it first.
const n = new Engine(8, 8);
n.add_layer('mid');
const mid = n.active_layer();
n.fill_rect(mid, 0, 0, 1, 1, [255, 0, 0, 255]);
n.add_layer('top');
const ntop = n.active_layer();
n.fill_rect(ntop, 4, 4, 1, 1, [0, 0, 255, 255]);
assert.equal(n.set_active_layer(mid), true);
const merged = n.merge_down();
assert.equal(merged, mid - 1);
assert.equal(n.layer_count(), 2);
const names = JSON.parse(n.project_json('active-middle')).layers.map((layer) => layer.name);
assert.deepEqual(names, ['Background', 'top']);
n.composite_into(out);
assert.deepEqual([...out.slice(0, 4)], [255, 0, 0, 255]);
const no = (4 * 8 + 4) * 4;
assert.deepEqual([...out.slice(no, no + 4)], [0, 0, 255, 255]);
n.free();

// Add a layer directly above a reference layer.
const al = new Engine(8, 8);
const abg = al.active_layer();
const atop = al.add_layer('Top');
const amid = al.add_layer_above(abg, 'Mid');
assert.equal(al.active_layer(), amid);
assert.equal(al.layer_count(), 3);
assert.deepEqual(JSON.parse(al.project_json('add')).layers.map((layer) => layer.name), ['Background', 'Mid', 'Top']);
al.undo();
assert.equal(al.layer_count(), 2);
al.redo();
assert.equal(al.layer_count(), 3);
al.free();

// New group, group the top layer, then ungroup.
const gr = new Engine(8, 8);
const grbg = gr.active_layer();
const grtop = gr.add_layer('Top');
const grempty = gr.new_group_above(grtop, 'Empty');
assert.equal(gr.active_layer(), grempty);
const grwrap = gr.group_layer(grtop, 'Wrapped');
assert.equal(gr.active_layer(), grwrap);
assert.equal(gr.layer_count(), 4);
assert.equal(gr.ungroup(grwrap), grtop);
gr.undo();
assert.equal(gr.layer_count(), 4);
gr.free();

// Move the active layer among its siblings.
const mv = new Engine(8, 8);
mv.add_layer('B');
const mvc = mv.add_layer('C');
assert.equal(mv.layer_index(mvc), 2);
assert.equal(mv.move_layer_relative(-1), mvc);
assert.equal(mv.layer_index(mvc), 1);
mv.undo();
assert.equal(mv.layer_index(mvc), 2);
mv.free();

// Toggle a layer's visible and locked flags.
const vp = new Engine(8, 8);
const vpid = vp.active_layer();
vp.set_layer_visible(vpid, false);
assert.equal(vp.layer_count(), 1);
vp.set_layer_locked(vpid, true);
vp.set_layer_blend(vpid, 'multiply', 'Blend Normal → Multiply Background');
const vpjson = JSON.parse(vp.project_json('props'));
assert.equal(vpjson.layers[0].visible, false);
assert.equal(vpjson.layers[0].locked, true);
assert.equal(vpjson.layers[0].blendMode, 'multiply');
vp.undo();
assert.equal(JSON.parse(vp.project_json('props')).layers[0].blendMode, 'normal');
assert.equal(JSON.parse(vp.project_json('props')).layers[0].locked, true);
vp.free();

// Delete a layer and select the neighbour.
const dl = new Engine(8, 8);
const dbg = dl.active_layer();
const dtop = dl.add_layer('Top');
const dmid = dl.add_layer('Mid');
assert.equal(dl.delete_layer(dmid), dtop);
assert.equal(dl.layer_count(), 2);
assert.deepEqual(JSON.parse(dl.project_json('delete')).layers.map((layer) => layer.name), ['Background', 'Top']);
dl.undo();
assert.equal(dl.layer_count(), 3);
dl.free();

// Duplicate a layer above its source and keep its pixels.
const d = new Engine(8, 8);
const src = d.add_layer('Source');
d.fill_rect(src, 2, 2, 1, 1, [12, 34, 56, 255]);
const dup = d.duplicate_layer(src);
assert.notEqual(dup, src);
assert.equal(d.active_layer(), dup);
assert.equal(d.layer_count(), 3);
const dnames = JSON.parse(d.project_json('duplicate')).layers.map((layer) => layer.name);
assert.deepEqual(dnames, ['Background', 'Source', 'Source']);
d.composite_into(out);
const dofs = (2 * 8 + 2) * 4;
assert.deepEqual([...out.slice(dofs, dofs + 4)], [12, 34, 56, 255]);
assert.equal(d.undo(), true);
assert.equal(d.layer_count(), 2);
assert.equal(d.redo(), true);
assert.equal(d.layer_count(), 3);
d.free();

// Image Size / Canvas Size go through the same handle.
const rs = new Engine(8, 4);
rs.resize(4, 2);
assert.equal(rs.width(), 4);
assert.equal(rs.height(), 2);
rs.resize_canvas(10, 6, 0.5, 0.5);
assert.equal(rs.width(), 10);
assert.equal(rs.height(), 6);
rs.free();

// Rotate/flip are whole-document geometry: dimensions swap on a quarter turn
// and the pixels follow, with no resampling.
const g = new Engine(8, 4);
g.fill_rect(g.active_layer(), 1, 0, 1, 1, [255, 0, 0, 255]);
g.rotate(1);
assert.equal(g.width(), 4);
assert.equal(g.height(), 8);
g.composite_into(out);
const go = (1 * 4 + 3) * 4;
assert.deepEqual([...out.slice(go, go + 4)], [255, 0, 0, 255]);
g.flip(true);
g.composite_into(out);
assert.deepEqual([...out.slice(1 * 4 * 4, 1 * 4 * 4 + 4)], [255, 0, 0, 255]);
g.free();

// Trim uniform borders: one off-origin pixel becomes a 1x1 document, and an
// already-tight white document reports no change.
const tm = new Engine(8, 8);
tm.fill_rect(tm.active_layer(), 2, 3, 1, 1, [10, 20, 30, 255]);
assert.equal(tm.trim(0), true);
assert.equal(tm.width(), 1);
assert.equal(tm.height(), 1);
const trimmed = new Uint8Array(4);
assert.equal(tm.composite_into(trimmed), 4);
assert.deepEqual([...trimmed], [10, 20, 30, 255]);
tm.free();
const tight = new Engine(8, 8);
assert.equal(tight.trim(0), false);
tight.free();
console.log('wasm engine smoke: ok');
