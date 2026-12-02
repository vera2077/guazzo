#!/usr/bin/env node
/**
 * engine-cli.mjs - deterministic, headless whole-app engine driver.
 *
 * The "outside" view of the Guazzo engine used by the rust-anything whole-app
 * recording harness (ADR-011). One scenario, two backends, byte-identical
 * canonical output:
 *
 *   node scripts/engine-cli.mjs scenario.json --backend ts    # original engine
 *   node scripts/engine-cli.mjs scenario.json --backend wasm  # Rust facade
 */
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";

function ftNum(v, d) { return typeof v === "number" && Number.isFinite(v) ? v : d; }
function ftArr(v, len) { return Array.isArray(v) && v.length === len ? v.map(n => ftNum(n, 0)) : new Array(len).fill(0); }
function ftSolve(a, b) {
  const n = b.length;
  const m = a.map(row => row.slice());
  const x = b.slice();
  for (let col = 0; col < n; col++) {
    let pivot = col;
    for (let r = col + 1; r < n; r++) if (Math.abs(m[r][col]) > Math.abs(m[pivot][col])) pivot = r;
    if (Math.abs(m[pivot][col]) < 1e-12) return null;
    if (pivot !== col) { const t = m[pivot]; m[pivot] = m[col]; m[col] = t; const tb = x[pivot]; x[pivot] = x[col]; x[col] = tb; }
    const d = m[col][col];
    for (let c = col; c < n; c++) m[col][c] /= d;
    x[col] /= d;
    for (let r = 0; r < n; r++) {
      if (r === col) continue;
      const f = m[r][col];
      if (Math.abs(f) < 1e-15) continue;
      for (let c = col; c < n; c++) m[r][c] -= f * m[col][c];
      x[r] -= f * x[col];
    }
  }
  return x;
}
function ftInverse(m0) {
  const inv = [[0, 0, 0], [0, 0, 0], [0, 0, 0]];
  for (let col = 0; col < 3; col++) {
    const rows = m0.map(row => row.slice());
    const rhs = [col === 0 ? 1 : 0, col === 1 ? 1 : 0, col === 2 ? 1 : 0];
    const x = ftSolve(rows, rhs);
    if (!x) return null;
    for (let r = 0; r < 3; r++) inv[r][col] = x[r];
  }
  return inv;
}
function ftHomography(src, dst) {
  const a = [];
  const b = [];
  for (let i = 0; i < 4; i++) {
    const [x, y] = src[i];
    const [u, v] = dst[i];
    a.push([x, y, 1, 0, 0, 0, -u * x, -u * y]); b.push(u);
    a.push([0, 0, 0, x, y, 1, -v * x, -v * y]); b.push(v);
  }
  const h = ftSolve(a, b);
  return h ? [[h[0], h[1], h[2]], [h[3], h[4], h[5]], [h[6], h[7], 1]] : null;
}
function ftApply(h, p) {
  const w = h[2][0] * p[0] + h[2][1] * p[1] + h[2][2];
  if (Math.abs(w) < 1e-9) return p;
  return [(h[0][0] * p[0] + h[0][1] * p[1] + h[0][2]) / w, (h[1][0] * p[0] + h[1][1] * p[1] + h[1][2]) / w];
}
function ftBaseForward(p, rx, ry, s) {
  const u0 = p[0] - rx, v0 = p[1] - ry;
  const sx = Math.abs(s.scaleX) < 1e-9 ? 1e-4 : s.scaleX;
  const sy = Math.abs(s.scaleY) < 1e-9 ? 1e-4 : s.scaleY;
  let u = (u0 + s.skewX * v0) * sx;
  let v = (v0 + s.skewY * u0) * sy;
  const rad = s.angleDeg * Math.PI / 180;
  const cos = Math.cos(rad), sin = Math.sin(rad);
  const r = u * cos - v * sin;
  v = u * sin + v * cos;
  u = r;
  return [rx + u + s.dx, ry + v + s.dy];
}
function ftMatrix(s, bb) {
  const rx = bb.x + bb.w * Math.max(0, Math.min(1, s.reference[0]));
  const ry = bb.y + bb.h * Math.max(0, Math.min(1, s.reference[1]));
  const src = [[bb.x, bb.y], [bb.x + bb.w, bb.y], [bb.x + bb.w, bb.y + bb.h], [bb.x, bb.y + bb.h]];
  const cx = bb.x + bb.w / 2, cy = bb.y + bb.h / 2;
  const dst = src.map(p => ftBaseForward(p, rx, ry, s));
  for (let i = 0; i < 4; i++) {
    dst[i][0] += (dst[i][0] - cx) * s.perspective[i];
    dst[i][1] += (dst[i][1] - cy) * s.perspective[i];
  }
  return ftHomography(src, dst) || [[1, 0, s.dx], [0, 1, s.dy], [0, 0, 1]];
}
function ftWarpOffset(s, sx, sy, bb) {
  if (!s.warp.enabled || s.warp.grid < 2 || s.warp.offsets.length < s.warp.grid * s.warp.grid) return [0, 0];
  const g = s.warp.grid;
  const u = Math.max(0, Math.min(1, (sx - bb.x) / bb.w)) * (g - 1);
  const v = Math.max(0, Math.min(1, (sy - bb.y) / bb.h)) * (g - 1);
  const x0 = Math.floor(u), y0 = Math.floor(v);
  const x1 = Math.min(x0 + 1, g - 1), y1 = Math.min(y0 + 1, g - 1);
  const fx = u - x0, fy = v - y0;
  const at = (gx, gy) => s.warp.offsets[gy * g + gx] || [0, 0];
  const a = at(x0, y0), b = at(x1, y0), c = at(x0, y1), d = at(x1, y1);
  return [
    (a[0] * (1 - fx) + b[0] * fx) * (1 - fy) + (c[0] * (1 - fx) + d[0] * fx) * fy,
    (a[1] * (1 - fx) + b[1] * fx) * (1 - fy) + (c[1] * (1 - fx) + d[1] * fx) * fy,
  ];
}
function fullTransformGrid(grid, op, bboxFn, samples, explicitBbox) {
  const bb = explicitBbox || bboxFn(grid);
  if (!bb || bb.w < 1 || bb.h < 1) return;
  const s = {
    angleDeg: ftNum(op.angleDeg, 0), scaleX: ftNum(op.scaleX, 1), scaleY: ftNum(op.scaleY, 1),
    dx: ftNum(op.dx, 0), dy: ftNum(op.dy, 0), skewX: ftNum(op.skewX, 0), skewY: ftNum(op.skewY, 0),
    perspective: ftArr(op.perspective, 4), reference: ftArr(op.reference, 2),
    warp: op.warp || { enabled: false, grid: 5, offsets: [] },
  };
  if (s.reference[0] === 0) s.reference[0] = 0.5;
  if (s.reference[1] === 0) s.reference[1] = 0.5;
  const src = new Uint8ClampedArray(bb.w * bb.h * 4);
  grid.readRect(bb.x, bb.y, bb.w, bb.h, src);
  const h = ftMatrix(s, bb);
  const inv = ftInverse(h);
  if (!inv) return;
  const corners = [[bb.x, bb.y], [bb.x + bb.w, bb.y], [bb.x + bb.w, bb.y + bb.h], [bb.x, bb.y + bb.h]];
  let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity, warpMax = 0;
  if (s.warp.enabled) for (const o of s.warp.offsets || []) warpMax = Math.max(warpMax, Math.abs(o[0] || 0), Math.abs(o[1] || 0));
  for (const p of corners) {
    const q = ftApply(h, p);
    minX = Math.min(minX, q[0] - warpMax); maxX = Math.max(maxX, q[0] + warpMax);
    minY = Math.min(minY, q[1] - warpMax); maxY = Math.max(maxY, q[1] + warpMax);
  }
  const x0 = Math.max(0, Math.floor(minX)), y0 = Math.max(0, Math.floor(minY));
  const x1 = Math.min(grid.width, Math.ceil(maxX)), y1 = Math.min(grid.height, Math.ceil(maxY));
  grid.fillRect(bb.x, bb.y, bb.w, bb.h, [0, 0, 0, 0]);
  if (x1 <= x0 || y1 <= y0) return;
  const dw = x1 - x0, dh = y1 - y0;
  const out = new Uint8ClampedArray(dw * dh * 4);
  const smp = samples.emptySample();
  const rgb = new Float32Array(3);
  for (let py = 0; py < dh; py++) {
    for (let px = 0; px < dw; px++) {
      const d = ftApply(inv, [x0 + px + 0.5, y0 + py + 0.5]);
      const w = ftWarpOffset(s, d[0], d[1], bb);
      samples.samplePremul(src, bb.w, bb.h, d[0] + w[0] - bb.x - 0.5, d[1] + w[1] - bb.y - 0.5, smp, false);
      const o = (py * dw + px) * 4;
      if (smp.a > 0) {
        samples.straightRGB(smp, rgb);
        out[o] = rgb[0]; out[o + 1] = rgb[1]; out[o + 2] = rgb[2]; out[o + 3] = smp.a * 255;
      }
    }
  }
  grid.writeRect(x0, y0, dw, dh, out);
}
function fullTransformLayer(layer, op, bboxFn, samples, recipeAfterTransform) {
  const bb = bboxFn(layer.grid);
  const affineOnly = ftNum(op.skewX, 0) === 0 && ftNum(op.skewY, 0) === 0 && ftArr(op.perspective, 4).every(v => v === 0) && !op.warp?.enabled;
  if (layer.textData) {
    if (affineOnly && recipeAfterTransform) {
      const centre = bb ? { x: bb.x + bb.w / 2, y: bb.y + bb.h / 2 } : null;
      layer.textData = recipeAfterTransform(layer.textData, { angleDeg: op.angleDeg ?? 0, scaleX: op.scaleX ?? 1, scaleY: op.scaleY ?? 1, dx: op.dx ?? 0, dy: op.dy ?? 0 }, centre);
    } else {
      layer.textData = undefined;
    }
  }
  fullTransformGrid(layer.grid, op, bboxFn, samples);
  if (layer.mask) fullTransformGrid(layer.mask, op, bboxFn, samples);
}
function ftOver(dst, src) {
  for (let i = 0; i < dst.length; i += 4) {
    const sa = src[i + 3] / 255, da = dst[i + 3] / 255;
    const oa = sa + da * (1 - sa);
    if (oa === 0) { dst[i] = dst[i + 1] = dst[i + 2] = dst[i + 3] = 0; continue; }
    const w = (1 - sa) * da;
    for (let c = 0; c < 3; c++) dst[i + c] = (sa * src[i + c] + w * dst[i + c]) / oa;
    dst[i + 3] = oa * 255;
  }
}
function fullTransformSelection(layer, selection, op, bboxFn, samples, GridCtor) {
  const bb = selection.bbox();
  if (!bb) return;
  const w = layer.grid.width, h = layer.grid.height;
  const cut = new GridCtor(w, h);
  const selGrid = new GridCtor(w, h);
  const raw = new Uint8ClampedArray(bb.w * bb.h * 4);
  layer.grid.readRect(bb.x, bb.y, bb.w, bb.h, raw);
  const selRaw = new Uint8ClampedArray(bb.w * bb.h * 4);
  for (let y = 0; y < bb.h; y++) {
    for (let x = 0; x < bb.w; x++) {
      const a = selection.alphaAt(bb.x + x, bb.y + y) / 255;
      const o = (y * bb.w + x) * 4;
      raw[o + 3] = raw[o + 3] * a;
      selRaw[o + 3] = selection.alphaAt(bb.x + x, bb.y + y);
    }
  }
  cut.writeRect(bb.x, bb.y, bb.w, bb.h, raw);
  selGrid.writeRect(bb.x, bb.y, bb.w, bb.h, selRaw);
  fullTransformGrid(cut, op, bboxFn, samples, bb);
  fullTransformGrid(selGrid, op, bboxFn, samples, bb);
  const base = new Uint8ClampedArray(bb.w * bb.h * 4);
  layer.grid.readRect(bb.x, bb.y, bb.w, bb.h, base);
  for (let y = 0; y < bb.h; y++) {
    for (let x = 0; x < bb.w; x++) {
      const keep = 1 - selection.alphaAt(bb.x + x, bb.y + y) / 255;
      base[(y * bb.w + x) * 4 + 3] *= keep;
    }
  }
  layer.grid.writeRect(bb.x, bb.y, bb.w, bb.h, base);
  const touched = bboxFn(cut);
  if (!touched) return;
  const tw = Math.min(touched.w, w - touched.x), th = Math.min(touched.h, h - touched.y);
  if (tw < 1 || th < 1) return;
  const dest = new Uint8ClampedArray(tw * th * 4);
  const src = new Uint8ClampedArray(tw * th * 4);
  layer.grid.readRect(touched.x, touched.y, tw, th, dest);
  cut.readRect(touched.x, touched.y, tw, th, src);
  ftOver(dest, src);
  layer.grid.writeRect(touched.x, touched.y, tw, th, dest);
  for (let y = bb.y; y < bb.y + bb.h; y++) for (let x = bb.x; x < bb.x + bb.w; x++) selection.setAlpha(x, y, 0);
  const moved = new Uint8ClampedArray(tw * th * 4);
  selGrid.readRect(touched.x, touched.y, tw, th, moved);
  for (let y = 0; y < th; y++) {
    for (let x = 0; x < tw; x++) {
      const a = moved[(y * tw + x) * 4 + 3];
      if (a > 0) selection.setAlpha(touched.x + x, touched.y + y, a);
    }
  }
}
function die(message) {
  process.stderr.write(`engine-cli: ${message}\n`);
  process.exit(2);
}

const argv = process.argv.slice(2);
if (argv.length === 0) die("usage: engine-cli.mjs <scenario.json> [--backend ts|wasm]");

// trycmd stages recorded files into cwd and rewrites @name to a path at replay.
// --build prepends its flags before the recorded case args, so the scenario
// is not necessarily argv[0]; resolve it below after unit-owned commands.
const backendFlag = argv.indexOf("--backend");
const backendName =
  (backendFlag >= 0 ? argv[backendFlag + 1] : undefined) ??
  process.env.GUAZZO_ENGINE ??
  "ts";
if (backendName !== "ts" && backendName !== "wasm") die(`unknown backend ${backendName}`);
// A unit-owned command: `blend` is answered by the gated blend-rs port in the
// Rust front door and by blend.ts / blend_pixel in the two recording backends.
const positional = argv.filter(
  (a, i) =>
    a !== "--backend" &&
    !a.startsWith("--") &&
    !(backendFlag >= 0 && i === backendFlag + 1),
);
if (positional[0] === "blend") {
  const mode = positional[1];
  const src = JSON.parse(positional[2]);
  const dst = JSON.parse(positional[3]);
  const x = positional[4] === undefined ? undefined : Number(positional[4]);
  const y = positional[5] === undefined ? undefined : Number(positional[5]);
  let out;
  if (backendName === "ts") {
    const { blendPixel } = await import(new URL("../src/engine/blend.ts", import.meta.url));
    out = blendPixel(mode, src, dst, x, y);
  } else {
    const { blendPixel } = await import(
      new URL("../rust/blend-rs/pkg/blend_rs.js", import.meta.url)
    );
    out = JSON.parse(blendPixel(JSON.stringify(mode), src, dst, x ?? null, y ?? null));
  }
  process.stdout.write(`blend ${mode} ${JSON.stringify(out)}\n`);
  process.exit(0);
}
// trycmd rewrites @name to the staged path; accept both at record and replay.
const scenarioArg = argv.find((a) => a.startsWith("@") || a.endsWith(".json"));
if (!scenarioArg) die("usage: engine-cli.mjs <scenario.json> [--backend ts|wasm]");
const scenarioPath = scenarioArg.startsWith("@") ? scenarioArg.slice(1) : scenarioArg;

/** Small mirror of the app undo model: labels + project snapshots. */
class MirrorHistory {
  entries = [];
  position = 0;
  reset() { this.entries = []; this.position = 0; }
  push(label, before, after) {
    this.entries.length = this.position;
    this.entries.push({ label, before, after });
    this.position++;
  }
  labels() { return this.entries.map((e) => e.label); }
  undo() {
    if (this.position === 0) return null;
    this.position--;
    return this.entries[this.position].before;
  }
  redo() {
    if (this.position >= this.entries.length) return null;
    const after = this.entries[this.position].after;
    this.position++;
    return after;
  }
}

const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");

function flattenProjectLayers(list, depth = 0, out = []) {
  for (const layer of list) {
    out.push({ ...layer, depth });
    if (Array.isArray(layer.children)) flattenProjectLayers(layer.children, depth + 1, out);
  }
  return out;
}

function psdSummary(imported, mods) {
  const project = JSON.parse(JSON.stringify(mods.io.serializeProject(imported, "case")));
  const layers = flattenProjectLayers(project.layers)
    .map((l) => `${l.depth}:${l.name}:${l.kind ?? "pixel"}:${l.visible ? 1 : 0}:${l.locked ? 1 : 0}:${l.blendMode}`)
    .join("|");
  const pixels = imported.composite();
  const hash = sha256(Buffer.from(pixels.buffer, pixels.byteOffset, pixels.byteLength));
  return `${imported.width}x${imported.height}:${layers}:${hash}`;
}

function psdWriteRead(doc, ag, mods) {
  const { psd } = mods.psdexport.buildPsdForExport(doc, "Flattened");
  const bytes = new Uint8Array(ag.writePsd(psd, { generateThumbnail: false }));
  return mods.psd.psdToDocument(ag.readPsd(bytes, { useImageData: true }));
}

function psdRoundtripSummary(doc, ag, mods) {
  return psdSummary(psdWriteRead(doc, ag, mods), mods);
}

function clipRect(doc, selection) {
  const b = selection ? selection.bbox() : null;
  if (b) return { x: b.x, y: b.y, w: b.w, h: b.h };
  return { x: 0, y: 0, w: doc.width, h: doc.height };
}

function clipCopyPixels(doc, active, r, merged, selection) {
  const buf = new Uint8ClampedArray(r.w * r.h * 4);
  if (merged) doc.compositeRect(r.x, r.y, r.w, r.h, buf);
  else active.grid.readRect(r.x, r.y, r.w, r.h, buf);
  if (selection) {
    for (let y = 0; y < r.h; y++) {
      for (let x = 0; x < r.w; x++) {
        const cov = selection.alphaAt(r.x + x, r.y + y);
        if (cov >= 255) continue;
        const at = (y * r.w + x) * 4 + 3;
        buf[at] = Math.round((buf[at] ?? 0) * (cov / 255));
      }
    }
  }
  return buf;
}

function clipCrop(data, sourceW, sx, sy, w, h) {
  const out = new Uint8ClampedArray(w * h * 4);
  for (let y = 0; y < h; y++) {
    for (let x = 0; x < w; x++) {
      const src = ((sy + y) * sourceW + sx + x) * 4;
      const dst = (y * w + x) * 4;
      for (let c = 0; c < 4; c++) out[dst + c] = data[src + c] ?? 0;
    }
  }
  return out;
}

class TsBackend {
  constructor(modules) {
    this.modules = modules;
    this.history = new MirrorHistory();
    this.doc = null;
    this.active = null;
    this.saved = null;
    this.selection = null;
    this.clip = null;
    this.ag = modules.agpsd.loadAgPsd();
  }

  newDoc(width, height) {
    const { Document } = this.modules.document;
    this.doc = new Document(width, height);
    this.active = this.doc.addBackground("Background");
        this.history.reset();
        this.selection = null;
        this.clip = null;
      }

  projectJson() { return JSON.stringify(this.modules.io.serializeProject(this.doc, "case")); }
  psdRoundtrip() { return psdRoundtripSummary(this.doc, this.ag, this.modules); }

  compositeBytes() {
    const pixels = this.doc.composite();
    return Buffer.from(pixels.buffer, pixels.byteOffset, pixels.byteLength);
  }

  size() { return `${this.doc.width}x${this.doc.height}`; }
  activeIndex() { return this.doc.allLayers().indexOf(this.active); }
  labels() { return this.history.labels(); }

  layerAt(index) {
    const all = this.doc.allLayers();
    if (index < 0 || index >= all.length) die(`layer index ${index} out of range`);
    return all[index];
  }

  restore(state) {
    const { doc } = this.modules.io.deserializeProject(JSON.parse(state.json));
    this.doc = doc;
    this.active = this.doc.allLayers()[state.active] ?? this.doc.allLayers()[0];
  }

  record(label, before, beforeActive) {
    this.history.push(label, { json: before, active: beforeActive }, {
      json: this.projectJson(), active: this.activeIndex(),
    });
  }

  run(op) {
    switch (op.op) {
      case "new":
        this.newDoc(op.width, op.height);
        return;
      case "select":
        this.active = this.layerAt(op.index);
        return;
      case "add_above": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const layer = this.doc.addLayer(op.name);
        this.doc.moveLayer(layer, beforeActive + 1);
        this.active = layer;
        this.record("Add Layer", before, beforeActive);
        return;
      }
      case "fill": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const layer = op.index === undefined ? this.active : this.layerAt(op.index);
        layer.grid.fillRect(op.x, op.y, op.width, op.height, op.rgba);
        this.active = layer;
        this.record("Fill", before, beforeActive);
        return;
      }
      case "opacity": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const layer = this.layerAt(op.index);
        const v = Math.max(0, Math.min(100, Math.round(op.percent)));
        layer.opacity = v / 100;
        this.record("Opacity " + v + "% " + layer.name, before, beforeActive);
        return;
      }
      case "new_group_above": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const ref = this.layerAt(op.index);
        const parent = this.doc.parentOf(ref);
        const list = parent ? (parent.children ?? []) : this.doc.layers;
        const at = list.indexOf(ref);
        const { group } = this.modules.layerops.addGroupNode(this.doc, parent, at + 1);
        this.active = group;
        this.record("New Group", before, beforeActive);
        return;
      }
      case "group_layer": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const { group } = this.modules.layerops.groupLayerNode(this.doc, this.layerAt(op.index));
        this.active = group;
        this.record("Group Layers", before, beforeActive);
        return;
      }
      case "ungroup": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const { children } = this.modules.layerops.ungroupLayerNode(this.doc, this.layerAt(op.index));
        this.active = children[0] ?? this.doc.allLayers()[0];
        this.record("Ungroup", before, beforeActive);
        return;
      }
      case "rename": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const layer = this.layerAt(op.index);
        const prior = layer.name;
        layer.name = op.name;
        this.record("Rename " + prior + " → " + op.name, before, beforeActive);
        return;
      }
      case "smart_convert": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const layer = this.layerAt(op.index ?? this.active);
        if (layer.smart) return;
        const source = this.modules.smart.smartSourceFromGrid(layer.grid);
        if (!source) return;
        layer.smart = source;
        this.record("Convert to Smart Object — " + layer.name, before, beforeActive);
        return;
      }
      case "smart_rasterize": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const layer = this.layerAt(op.index ?? this.active);
        if (!layer.smart) return;
        layer.smart = undefined;
        this.record("Rasterize Smart Object — " + layer.name, before, beforeActive);
        return;
      }
      case "effects_set": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const layer = this.layerAt(op.index);
        layer.effects = this.modules.effects.normalizeLayerEffects(op.effects);
        this.record("Layer Style " + layer.name, before, beforeActive);
        return;
      }
      case "tiff_import": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const bytes = Uint8Array.from(Buffer.from(op.tiff, "base64"));
        const img = this.modules.tiff.decodeTiff(bytes);
        this.active.grid.writeRect(op.x ?? 0, op.y ?? 0, img.width, img.height, img.data);
        this.record("TIFF Import", before, beforeActive);
        return;
      }
      case "text_meta": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const layer = this.layerAt(op.index);
        layer.textData = JSON.parse(JSON.stringify(op.text));
        this.record("Text Spans", before, beforeActive);
        return;
      }
      case "mask_bake": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const layer = this.layerAt(op.index);
        const w = this.doc.width, h = this.doc.height;
        const mask = this.modules.document.createLayerMask(w, h);
        for (let y = 0; y < h; y++) for (let x = 0; x < w; x++) this.modules.document.setMaskAt(mask, x, y, x < w / 2 ? 255 : 0);
        layer.mask = mask;
        layer.maskHide = false;
        this.modules.document.bakeLayerMask(layer, w, h);
        this.record("Apply Layer Mask", before, beforeActive);
        return;
      }
      case "mask_set": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const layer = this.layerAt(op.index);
        if (!layer.mask) layer.mask = this.modules.document.createLayerMask(this.doc.width, this.doc.height);
        this.modules.document.setMaskAt(layer.mask, op.x, op.y, op.value);
        this.record("Paint Mask", before, beforeActive);
        return;
      }
      case "mask_dab": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const layer = this.layerAt(op.index);
        if (!layer.mask) layer.mask = this.modules.document.createLayerMask(this.doc.width, this.doc.height);
        this.modules.document.paintMaskDab(layer.mask, { x: op.x, y: op.y, radius: op.radius, hardness: op.hardness, alpha: op.alpha, value: op.value }, op.empty ?? 255);
        this.record("Paint Mask", before, beforeActive);
        return;
      }
      case "mask_fill": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const layer = this.layerAt(op.index);
        if (!layer.mask) layer.mask = this.modules.document.createLayerMask(this.doc.width, this.doc.height);
        if (this.selection) this.modules.document.fillMaskFromSelection(layer.mask, this.selection, op.hideOutside !== false, 255);
        this.record("Fill Mask From Selection", before, beforeActive);
        return;
      }
      case "mask_apply": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const layer = this.layerAt(op.index);
        if (layer.mask) this.modules.document.bakeLayerMask(layer, this.doc.width, this.doc.height);
        this.record("Apply Layer Mask", before, beforeActive);
        return;
      }
      case "visible": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.layerAt(op.index).visible = op.value;
        this.record("Show Layer", before, beforeActive);
        return;
      }
      case "locked": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.layerAt(op.index).locked = op.value;
        this.record("Lock Layer", before, beforeActive);
        return;
      }
      case "blend": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.layerAt(op.index).blendMode = op.mode;
        this.record(op.label ?? "Blend Mode", before, beforeActive);
        return;
      }
      case "move": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.doc.moveLayer(this.active, beforeActive + op.delta);
        if (this.activeIndex() !== beforeActive) this.record("Move Layer", before, beforeActive);
        return;
      }
      case "delete": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const countBefore = this.doc.allLayers().length;
        this.doc.removeLayer(this.layerAt(op.index));
        const next = Math.max(0, Math.min(op.index, this.doc.allLayers().length - 1));
        this.active = this.doc.allLayers()[next];
        if (this.doc.allLayers().length < countBefore) this.record("Delete Layer", before, beforeActive);
        return;
      }
      case "duplicate": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const src = this.layerAt(op.index);
        const copy = this.doc.addLayer(`${src.name} copy`);
        this.modules.document.cloneLayerContents(this.doc, src, copy);
        this.doc.moveLayer(copy, op.index + 1);
        this.active = copy;
        this.record("Duplicate Layer", before, beforeActive);
        return;
      }
      case "merge_down": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        if (beforeActive <= 0) die("cannot merge a bottom layer");
        const src = this.layerAt(beforeActive);
        const dst = this.layerAt(beforeActive - 1);
        this.modules.document.mergeLayerInto(src, dst);
        this.doc.removeLayer(src);
        this.active = dst;
        this.record("Merge Down", before, beforeActive);
        return;
      }
      case "flatten": {
        const pixels = this.doc.composite();
        const { Document } = this.modules.document;
        const next = new Document(this.doc.width, this.doc.height);
        const layer = next.addLayer("Flattened");
        layer.grid.writeRect(0, 0, next.width, next.height,
          new Uint8ClampedArray(pixels.buffer, pixels.byteOffset, pixels.byteLength));
        this.doc = next;
        this.active = layer;
        this.history.reset();
        return;
      }
      case "undo": {
        const state = this.history.undo();
        if (state) this.restore(state);
        return;
      }
      case "redo": {
        const state = this.history.redo();
        if (state) this.restore(state);
        return;
      }
      case "rotate": {
        const { rotate90, rotate180 } = this.modules.imageops;
        this.doc = op.turns === 2 ? rotate180(this.doc) : rotate90(this.doc, op.turns === -1 ? -1 : 1);
        const all = this.doc.allLayers();
        this.active = all[all.length - 1];
        this.history.reset();
        return;
      }
      case "flip": {
        this.doc = this.modules.imageops.flip(this.doc, op.axis);
        const all = this.doc.allLayers();
        this.active = all[all.length - 1];
        this.history.reset();
        return;
      }
      case "canvas": {
        this.doc = this.modules.resize.canvasResizeDocument(this.doc, op.width, op.height, op.ax, op.ay);
        const all = this.doc.allLayers();
        this.active = all[all.length - 1];
        this.history.reset();
        return;
      }
      case "resize": {
        this.doc = this.modules.resize.resizeDocument(this.doc, op.width, op.height);
        const all = this.doc.allLayers();
        this.active = all[all.length - 1];
        this.history.reset();
        return;
      }
      case "crop": {
        this.doc = this.modules.resize.cropDocument(this.doc, op.x, op.y, op.width, op.height);
        const all = this.doc.allLayers();
        this.active = all[all.length - 1];
        this.history.reset();
        return;
      }
      case "patternstamp": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.modules.paint.stampDab(this.active.grid, {
          x: op.x,
          y: op.y,
          radius: op.radius,
          hardness: op.hardness ?? 1,
          alpha: op.alpha ?? 1,
          color: op.color ?? [0, 0, 0],
          mode: op.mode ?? "normal",
          pattern: op.pattern,
          patternScale: op.patternScale ?? 1,
        });
        this.record("Pattern Stamp", before, beforeActive);
        return;
      }
      case "pencil": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const [r, g, b] = op.color;
        this.modules.paint.stampDab(this.active.grid, {
          x: op.x,
          y: op.y,
          radius: op.radius,
          hardness: op.hardness ?? 1,
          alpha: op.alpha ?? 1,
          color: [r, g, b],
          mode: op.mode ?? "normal",
          hard: true,
        });
        this.record("Paint", before, beforeActive);
        return;
      }
      case "dab": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const [r, g, b] = op.color;
        this.modules.paint.stampDab(this.active.grid, {
          x: op.x,
          y: op.y,
          radius: op.radius,
          hardness: op.hardness ?? 1,
          alpha: op.alpha ?? 1,
          color: [r, g, b],
          mode: op.mode ?? "normal",
        });
        this.record("Paint", before, beforeActive);
        return;
      }
      case "save": {
        this.saved = this.projectJson();
        this.history.reset();
        return;
      }
      case "load": {
        if (this.saved === null) die("no saved project");
        const loaded = this.modules.io.deserializeProject(JSON.parse(this.saved));
        this.doc = loaded.doc;
        const all = this.doc.allLayers();
        this.active = all[all.length - 1];
        this.history.reset();
        return;
      }
      case "content_fill": {
        if (!this.selection) die("no selection");
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const touched = this.modules.heal.contentAwareFill(this.active.grid, {
          x: op.x,
          y: op.y,
          w: op.width,
          h: op.height,
        }, this.selection);
        if (touched) this.record("Smart Fill", before, beforeActive);
        return;
      }
      case "spotheal": {
        if (!this.selection) die("no selection");
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const touched = this.modules.heal.spotHeal(this.active.grid, {
          x: op.x,
          y: op.y,
          w: op.width,
          h: op.height,
        }, this.selection);
        if (touched) this.record("Spot Healing", before, beforeActive);
        return;
      }
      case "patch": {
        if (!this.selection) die("no selection");
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const touched = this.modules.patch.patchFromOffset(this.active.grid, this.selection, op.dx, op.dy);
        if (touched) this.record("Patch", before, beforeActive);
        return;
      }
      case "clone": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.modules.retouch.cloneDab(this.active.grid, {
          x: op.x,
          y: op.y,
          radius: op.radius,
          hardness: op.hardness ?? 1,
          offsetX: op.offsetX,
          offsetY: op.offsetY,
          alpha: op.alpha ?? 0.85,
        });
        this.record("Clone", before, beforeActive);
        return;
      }
      case "smudge": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.modules.retouch.smudgeDab(this.active.grid, {
          x: op.x,
          y: op.y,
          radius: op.radius,
          hardness: op.hardness ?? 1,
          fromX: op.fromX,
          fromY: op.fromY,
          strength: op.strength,
        });
        this.record("Smudge", before, beforeActive);
        return;
      }
      case "focus": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.modules.retouch.focusDab(this.active.grid, {
          x: op.x,
          y: op.y,
          radius: op.radius,
          hardness: op.hardness ?? 1,
          strength: op.strength,
          mode: op.mode,
        });
        this.record("Focus", before, beforeActive);
        return;
      }
      case "sponge": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.modules.retouch.spongeDab(this.active.grid, {
          x: op.x,
          y: op.y,
          radius: op.radius,
          hardness: op.hardness ?? 1,
          amount: op.amount,
          mode: op.mode,
          vibrance: op.vibrance ?? false,
        });
        this.record("Sponge", before, beforeActive);
        return;
      }
      case "dodgeburn": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.modules.retouch.dodgeBurnDab(this.active.grid, {
          x: op.x,
          y: op.y,
          radius: op.radius,
          hardness: op.hardness ?? 1,
          amount: op.amount,
          mode: op.mode,
          range: op.range ?? "midtones",
        });
        this.record("Dodge / Burn", before, beforeActive);
        return;
      }
      case "redeye": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.modules.retouch.redEyeDab(this.active.grid, {
          x: op.x,
          y: op.y,
          radius: op.radius,
          hardness: op.hardness ?? 1,
          darken: op.darken,
        });
        this.record("Red Eye", before, beforeActive);
        return;
      }
      case "bgerase": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.modules.bgerase.backgroundEraseDab(this.active.grid, op.x, op.y, {
          radius: op.radius,
          hardness: op.hardness ?? 1,
          target: op.target,
          tolerance: op.tolerance ?? 0,
        });
        this.record("Background Erase", before, beforeActive);
        return;
      }
      case "colourreplace": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.modules.colourreplace.replaceColourDab(this.active.grid, op.x, op.y, {
          radius: op.radius,
          hardness: op.hardness ?? 1,
          target: op.target,
          tolerance: op.tolerance ?? 0,
          colour: op.colour,
        });
        this.record("Replace Colour", before, beforeActive);
        return;
      }
      case "flood": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const [r, g, b, a] = op.color;
        this.modules.flood.floodFill(this.active.grid, op.x, op.y, { r, g, b, a }, {
          tolerance: op.tolerance ?? 0,
          contiguous: op.contiguous ?? true,
        });
        this.record("Paint Bucket", before, beforeActive);
        return;
      }
      case "gradient": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.modules.gradient.fillGradient(this.active.grid, op.x, op.y, op.w, op.h, op.spec);
        this.record(`Gradient ${op.spec.kind}`, before, beforeActive);
        return;
      }
      case "erase_region": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const px = this.modules.flood.sampleGrid(this.active.grid, this.doc.width, this.doc.height);
        this.modules.flood.eraseRegion(this.active.grid, px, this.doc.width, this.doc.height, op.x, op.y, {
          tolerance: op.tolerance ?? 0,
          contiguous: op.contiguous ?? true,
          antialias: op.antialias ?? true,
          clip: this.selection ?? undefined,
        });
        this.record("Magic Eraser", before, beforeActive);
        return;
      }
      case "wand": {
        const px = this.modules.flood.sampleGrid(this.active.grid, this.doc.width, this.doc.height);
        const found = this.modules.flood.magicWand(px, this.doc.width, this.doc.height, op.x, op.y, {
          tolerance: op.tolerance ?? 0,
          contiguous: op.contiguous ?? true,
          antialias: op.antialias ?? true,
        });
        if (!found) die("wand: nothing selected");
        this.selection = found.mask;
        return;
      }
      case "quickselect": {
        const px = this.modules.flood.sampleGrid(this.active.grid, this.doc.width, this.doc.height);
        const ix = Math.round(op.x), iy = Math.round(op.y);
        const found = this.modules.flood.magicWand(px, this.doc.width, this.doc.height, ix, iy, {
          tolerance: op.tolerance ?? 32,
          contiguous: true,
          antialias: true,
        });
        if (!found) die("quickselect: nothing selected");
        if (!this.selection) this.selection = new this.modules.mask.SelectionMask(this.doc.width, this.doc.height);
        const subtract = op.mode === "subtract";
        const box = found.bbox;
        for (let yy = box.y; yy < box.y + box.h; yy++) {
          for (let xx = box.x; xx < box.x + box.w; xx++) {
            const a = found.mask.alphaAt(xx, yy);
            if (a === 0) continue;
            const prev = this.selection.alphaAt(xx, yy);
            if (subtract) {
              if (prev > 0) this.selection.setAlpha(xx, yy, Math.max(0, prev - a));
            } else if (a > prev) {
              this.selection.setAlpha(xx, yy, a);
            }
          }
        }
        return;
      }
        case "copy": {
          const r = clipRect(this.doc, this.selection);
          this.clip = { w: r.w, h: r.h, data: clipCopyPixels(this.doc, this.active, r, op.merged ?? false, this.selection) };
          return;
        }
        case "cut": {
          const before = this.projectJson();
          const beforeActive = this.activeIndex();
          const r = clipRect(this.doc, this.selection);
          this.clip = { w: r.w, h: r.h, data: clipCopyPixels(this.doc, this.active, r, false, this.selection) };
          if (this.selection) this.modules.mask.clearMasked(this.active.grid, this.selection);
          else this.active.grid.fillRect(r.x, r.y, r.w, r.h, [0, 0, 0, 0]);
          this.record("Cut", before, beforeActive);
          return;
        }
        case "paste": {
          if (!this.clip) die("no clipboard");
          const before = this.projectJson();
          const beforeActive = this.activeIndex();
          const w = Math.min(this.clip.w, this.doc.width);
          const h = Math.min(this.clip.h, this.doc.height);
          const x = (this.doc.width - w) >> 1;
          const y = (this.doc.height - h) >> 1;
          const sx = Math.max(0, (this.clip.w - w) >> 1);
          const sy = Math.max(0, (this.clip.h - h) >> 1);
          const name = "Pasted " + this.clip.w + " × " + this.clip.h;
          const layer = this.doc.addLayer(name);
          layer.grid.writeRect(x, y, w, h, clipCrop(this.clip.data, this.clip.w, sx, sy, w, h));
          this.active = layer;
          this.record("Add Layer", before, beforeActive);
          return;
        }
        case "select_all": {
        this.selection = new this.modules.mask.SelectionMask(this.doc.width, this.doc.height);
        this.selection.selectRect(0, 0, this.doc.width, this.doc.height);
        return;
      }
        case "quickmask_dab": {
        if (!this.selection) this.selection = new this.modules.mask.SelectionMask(this.doc.width, this.doc.height);
        const r = op.radius;
        for (let yy = -r; yy <= r; yy++) {
          for (let xx = -r; xx <= r; xx++) {
            const gx = Math.round(op.x + xx), gy = Math.round(op.y + yy);
            if (gx < 0 || gy < 0 || gx >= this.doc.width || gy >= this.doc.height) continue;
            if (xx * xx + yy * yy > r * r) continue;
            this.selection.setAlpha(gx, gy, op.target);
          }
        }
        return;
      }
      case "deselect": {
        this.selection = null;
        return;
      }
        case "select_rect": {
        this.selection = new this.modules.mask.SelectionMask(this.doc.width, this.doc.height);
        this.selection.selectRect(op.x, op.y, op.width, op.height);
        return;
      }
      case "select_ellipse": {
        this.selection = new this.modules.mask.SelectionMask(this.doc.width, this.doc.height);
        this.selection.selectEllipse(op.x, op.y, op.width, op.height);
        return;
      }
      case "magnetic": {
        const pts = op.points.map((p) => ({ x: p[0], y: p[1] }));
        const snapped = this.modules.magnetic.snapToEdges(
          this.doc.composite(),
          this.doc.width,
          this.doc.height,
          pts,
          op.radius ?? 4,
        );
        this.selection = new this.modules.mask.SelectionMask(this.doc.width, this.doc.height);
        this.selection.selectPolygon(snapped.map((p) => [p.x, p.y]), op.winding ?? "evenodd");
        return;
      }
      case "select_polygon": {
        this.selection = new this.modules.mask.SelectionMask(this.doc.width, this.doc.height);
        const pts = op.points.map(([x, y]) => [x, y]);
        this.selection.selectPolygon(pts, op.winding ?? "evenodd");
        return;
      }
      case "invertselection": {
        if (!this.selection) die("no selection");
        this.selection.invert();
        return;
      }
      case "colourrangeselection": {
        this.selection = this.modules.selectops.colourRangeSelection(
          this.modules.flood.sampleGrid(this.active.grid, this.doc.width, this.doc.height),
          this.doc.width,
          this.doc.height,
          op.colour,
          op.fuzziness ?? 40,
        );
        return;
      }
      case "similarselection": {
        if (!this.selection) die("no selection");
        this.selection = this.modules.selectops.similarSelection(
          this.selection,
          this.modules.flood.sampleGrid(this.active.grid, this.doc.width, this.doc.height),
          this.doc.width,
          this.doc.height,
          op.tolerance ?? 32,
        );
        return;
      }
      case "growselection": {
        if (!this.selection) die("no selection");
        this.selection = this.modules.selectops.growSelection(
          this.selection,
          this.modules.flood.sampleGrid(this.active.grid, this.doc.width, this.doc.height),
          this.doc.width,
          this.doc.height,
          op.tolerance ?? 32,
        );
        return;
      }
      case "borderselection": {
        if (!this.selection) die("no selection");
        this.selection = this.modules.selectops.borderSelection(this.selection, op.width ?? 4);
        return;
      }
      case "smoothselection": {
        if (!this.selection) die("no selection");
        this.selection = this.modules.selectops.smoothSelection(this.selection, op.radius ?? 2);
        return;
      }
      case "featherselection": {
        if (!this.selection) die("no selection");
        this.selection = this.modules.selectops.featherSelection(this.selection, op.radius ?? 2);
        return;
      }
      case "expandselection": {
        if (!this.selection) die("no selection");
        this.selection = this.modules.selectops.expandSelection(this.selection, op.radius ?? 2);
        return;
      }
      case "contractselection": {
        if (!this.selection) die("no selection");
        this.selection = this.modules.selectops.contractSelection(this.selection, op.radius ?? 2);
        return;
      }
      case "refine": {
        if (!this.selection) die("no selection");
        this.selection = this.modules.refine.refineSelection(
          this.selection,
          this.modules.flood.sampleGrid(this.active.grid, this.doc.width, this.doc.height),
          this.doc.width,
          this.doc.height,
          { radius: op.radius ?? 8, feather: op.feather ?? 0 },
        );
        return;
      }
      case "spherizefilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const mode = op.mode === "pinch" ? "pinch" : "spherize";
        this.modules.filters2.spherize(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.amount ?? 50, mode);
        this.record(mode === "pinch" ? "Pinch" : "Spherize", before, beforeActive);
        return;
      }
      case "motionblurfilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.modules.filters2.motionBlur(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.angleDeg ?? 0, op.distance ?? 12);
        this.record("Motion Blur", before, beforeActive);
        return;
      }
      case "simpleadjust": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const kind = op.kind;
        const amount = op.amount ?? 0;
        this.modules.adjust.applyAdjustment(this.active.grid, op.x, op.y, op.w, op.h, { kind, amount });
        const label = kind === "brightness" ? "Brightness" : kind === "contrast" ? "Contrast" : kind === "saturation" ? "Saturation" : "Hue";
        this.record(label, before, beforeActive);
        return;
      }
      case "adjustment": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const kind = op.kind;
        const amount = op.amount ?? (kind === "posterize" ? 4 : kind === "threshold" ? 128 : 0);
        this.modules.adjust.applyAdjustment(this.active.grid, op.x, op.y, op.w, op.h, { kind, amount });
        const label = kind === "invert" ? "Invert" : kind === "grayscale" ? "Grayscale" : `${kind === "posterize" ? "Posterize" : "Threshold"} ${Math.round(amount)}`;
        this.record(label, before, beforeActive);
        return;
      }
      case "noisefilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.modules.filter.applyFilter(this.active.grid, op.x, op.y, op.w, op.h, { kind: "noise", amount: op.amount ?? 25 });
        this.record("Add Noise", before, beforeActive);
        return;
      }
      case "classicfilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const kind = op.kind;
        const amount = op.amount ?? (kind === "blur" ? 4 : 50);
        this.modules.filter.applyFilter(this.active.grid, op.x, op.y, op.w, op.h, { kind, amount });
        this.record(kind === "blur" ? "Gaussian Blur" : kind === "sharpen" ? "Sharpen" : "Unsharp Mask", before, beforeActive);
        return;
      }
      case "pixelatefilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.modules.filter.applyFilter(this.active.grid, op.x, op.y, op.w, op.h, { kind: "pixelate", amount: op.amount ?? 8 });
        this.record("Pixelate", before, beforeActive);
        return;
      }
      case "ripplefilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.modules.filters2.ripple(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.amount ?? 10, op.wavelength ?? 30, op.phase ?? 0);
        this.record("Ripple", before, beforeActive);
        return;
      }
      case "polarcoordinatesfilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const mode = op.mode === "polar-to-rect" ? "polar-to-rect" : "rect-to-polar";
        this.modules.filters2.polarCoordinates(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, mode);
        this.record("Polar Coordinates", before, beforeActive);
        return;
      }
      case "wavefilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.modules.filters2.wave(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.amplitude ?? 10, op.wavelength ?? 60, op.phase ?? 0);
        this.record("Wave", before, beforeActive);
        return;
      }
      case "radialblurfilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const mode = op.mode === "spin" ? "spin" : "zoom";
        this.modules.filters2.radialBlur(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.amount ?? 30, mode);
        this.record(mode === "spin" ? "Radial Blur (spin)" : "Radial Blur (zoom)", before, beforeActive);
        return;
      }
      case "twirlfilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.modules.filters2.twirl(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.angleDeg ?? 120);
        this.record("Twirl", before, beforeActive);
        return;
      }
      case "lensflarefilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.modules.filters2.lensFlare(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.cx, op.cy, op.brightness ?? 100);
        this.record("Lens Flare", before, beforeActive);
        return;
      }
      case "oilpaintfilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.modules.filters2.oilPaint(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.radius ?? 4, op.levels ?? 12);
        this.record("Oil Paint", before, beforeActive);
        return;
      }
      case "cloudsfilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const mode = op.mode === "difference" ? "difference" : "clouds";
        this.modules.filters2.clouds(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.seed ?? 8, op.opacity ?? 1, mode);
        this.record(mode === "difference" ? "Difference Clouds" : "Clouds", before, beforeActive);
        return;
      }
      case "tracecontourfilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.modules.filters2.traceContour(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.level ?? 128);
        this.record("Trace Contour", before, beforeActive);
        return;
      }
      case "findedgesfilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.modules.filters2.findEdges(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h });
        this.record("Find Edges", before, beforeActive);
        return;
      }
      case "embossfilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.modules.filters2.emboss(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.angleDeg ?? 135, op.height ?? 3, op.amount ?? 100);
        this.record("Emboss", before, beforeActive);
        return;
      }
      case "crystallizefilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.modules.filters2.crystallize(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.cell ?? 10);
        this.record("Crystallize", before, beforeActive);
        return;
      }
      case "highpassfilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.modules.filters2.highPass(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.radius ?? 4);
        this.record("High Pass", before, beforeActive);
        return;
      }
      case "minmaxfilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const mode = op.mode === "maximum" ? "maximum" : "minimum";
        this.modules.filters2.minMax(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.radius ?? 1, mode);
        this.record(mode === "maximum" ? "Maximum" : "Minimum", before, beforeActive);
        return;
      }
      case "offsetfilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.modules.filters2.offsetFilter(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.dx ?? 0, op.dy ?? 0);
        this.record("Offset", before, beforeActive);
        return;
      }
      case "solarize": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.modules.filters2.solarize(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.threshold ?? 128);
        this.record("Solarize", before, beforeActive);
        return;
      }
      case "dustscratches": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.modules.filters2.dustScratches(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.radius ?? 1);
        this.record("Dust & Scratches", before, beforeActive);
        return;
      }
      case "medianfilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.modules.filters2.medianFilter(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.radius ?? 1);
        this.record("Median", before, beforeActive);
        return;
      }
      case "boxblur": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.modules.filters2.boxBlur(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.radius, op.iterations ?? 2);
        this.record("Box Blur", before, beforeActive);
        return;
      }
      case "transform": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.modules.transform.transformLayer(this.active, {
          angleDeg: op.angleDeg ?? 0, scaleX: op.scaleX ?? 1, scaleY: op.scaleY ?? 1, dx: op.dx ?? 0, dy: op.dy ?? 0,
        });
        this.record("Transform", before, beforeActive);
        return;
      }
      case "full_transform": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        fullTransformLayer(this.active, op, this.modules.transform.gridBBox, this.modules.sample, this.modules.textmap.recipeAfterTransform);
        this.record("Full Transform", before, beforeActive);
        return;
      }
      case "full_transform_selection": {
        if (!this.selection) throw new Error("no selection");
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        fullTransformSelection(this.active, this.selection, op, this.modules.transform.gridBBox, this.modules.sample, this.modules.tile.TileGrid);
        this.record("Full Transform Selection", before, beforeActive);
        return;
      }
      case "perspective": {
        const result = this.modules.perspective.perspectiveCrop(this.doc, op.quad, op.width, op.height);
        this.doc = result.doc;
        const all = this.doc.allLayers();
        this.active = all[all.length - 1];
        this.history.reset();
        return;
      }
      case "erase_selection": {
        if (!this.selection) die("no selection");
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.modules.mask.clearMasked(this.active.grid, this.selection);
        this.record("Delete", before, beforeActive);
        return;
      }
      case "trim": {
        const pixels = this.doc.composite();
        const box = this.modules.imageops.trimBounds(
          new Uint8ClampedArray(pixels.buffer, pixels.byteOffset, pixels.byteLength),
          this.doc.width, this.doc.height, op.tolerance ?? 0,
        );
        if (box) this.doc = this.modules.resize.cropDocument(this.doc, box.x, box.y, box.w, box.h);
        const all = this.doc.allLayers();
        this.active = all[all.length - 1];
        this.history.reset();
        return;
      }
      case "shape": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.modules.shapes.drawShape(this.active.grid, op.spec);
        this.record(`Shape ${op.spec.kind}`, before, beforeActive);
        return;
      }
      case "fill_plane": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.modules.plane.fillPlane(this.active.grid, op.rect, op.color, {
          opacity: op.opacity,
          mode: op.mode,
        });
        this.record("Fill", before, beforeActive);
        return;
      }
      case "move_pixels": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        this.modules.move.applyLayerMove(
          this.active.grid,
          this.modules.move.snapshotGrid(this.active.grid),
          op.dx,
          op.dy,
        );
        this.record("Nudge", before, beforeActive);
        return;
      }
      case "psd_roundtrip":
        return;
      default:
        die(`unknown op ${op.op}`);
    }
  }
}

class WasmBackend {
  constructor(Engine, modules) {
    this.Engine = Engine;
    this.engine = new Engine(1, 1);
    this.saved = null;
    this.ag = modules.agpsd.loadAgPsd();
    this.modules = modules;
  }

  psdRoundtrip() {
    const bytes = new Uint8Array(this.engine.project_psd_bytes());
    const imported = this.modules.psd.psdToDocument(this.ag.readPsd(bytes, { useImageData: true }));
    return psdSummary(imported, this.modules);
  }

  newDoc(width, height) {
    this.engine.free?.();
    this.engine = new this.Engine(width, height);
  }

  projectJson() { return this.engine.project_json("case"); }

  compositeBytes() {
    const out = new Uint8Array(this.engine.width() * this.engine.height() * 4);
    const n = this.engine.composite_into(out);
    return Buffer.from(out.buffer, 0, n);
  }

  size() { return `${this.engine.width()}x${this.engine.height()}`; }
  activeIndex() { return this.engine.layer_index(this.engine.active_layer()); }

  activePixels() {
    const doc = this.modules.io.deserializeProject(JSON.parse(this.engine.project_json("case"))).doc;
    const all = doc.allLayers();
    const layer = all[this.engine.layer_index(this.engine.active_layer())] ?? all[all.length - 1];
    return this.modules.flood.sampleGrid(layer.grid, doc.width, doc.height);
  }
  labels() { return JSON.parse(this.engine.history_labels()); }

  /** WASM keeps opaque ids; resolve a flat index by probing the id space. */
  idForIndex(index) {
    if (index < 0) die(`layer index ${index} out of range`);
    for (let id = 1; id <= 2048; id++) {
      if (this.engine.layer_index(id) === index) return id;
    }
    die(`no layer id for index ${index}`);
  }

  run(op) {
    const e = this.engine;
    switch (op.op) {
      case "new": this.newDoc(op.width, op.height); return;
      case "select":
        if (!e.set_active_layer(this.idForIndex(op.index))) die(`cannot select ${op.index}`);
        return;
      case "add_above": e.add_layer_above(e.active_layer(), op.name); return;
      case "fill":
        if (op.index !== undefined && !e.set_active_layer(this.idForIndex(op.index))) {
          die(`cannot select ${op.index}`);
        }
        const pixels = new Uint8Array(op.width * op.height * 4);
        for (let i = 0; i < op.width * op.height; i++) pixels.set(op.rgba, i * 4);
        e.fill_rect(e.active_layer(), op.x, op.y, op.width, op.height, pixels);
        return;
      case "opacity": {
        const v = Math.max(0, Math.min(100, Math.round(op.percent)));
        const id = this.idForIndex(op.index);
        const project = JSON.parse(this.engine.project_json("case"));
        const flat = [];
        const walk = (nodes) => { for (const node of nodes || []) { flat.push(node); walk(node.children); } };
        walk(project.layers);
        const name = flat[op.index] && flat[op.index].name ? flat[op.index].name : "Layer";
        const label = "Opacity " + v + "% " + name;
        this.engine.set_layer_opacity(id, v / 100, label);
        return;
      }
      case "new_group_above": e.new_group_above(this.idForIndex(op.index), op.name); return;
      case "group_layer": e.group_layer(this.idForIndex(op.index), op.name); return;
      case "ungroup": e.ungroup(this.idForIndex(op.index)); return;
      case "rename": {
        const id = this.idForIndex(op.index);
        const project = JSON.parse(this.engine.project_json("case"));
        const flat = [];
        const walk = (nodes) => { for (const node of nodes || []) { flat.push(node); walk(node.children); } };
        walk(project.layers);
        const prior = flat[op.index] && flat[op.index].name ? flat[op.index].name : "Layer";
        this.engine.rename_layer(id, op.name, "Rename " + prior + " → " + op.name);
        return;
      }
      case "smart_convert": e.convert_to_smart(); return;
      case "smart_rasterize": e.rasterize_smart(); return;
      case "effects_set": {
        const id = this.idForIndex(op.index);
        const project = JSON.parse(this.engine.project_json("case"));
        const flat = [];
        const walk = (nodes) => { for (const node of nodes || []) { flat.push(node); walk(node.children); } };
        walk(project.layers);
        const name = flat[op.index] && flat[op.index].name ? flat[op.index].name : "Layer";
        e.set_layer_effects(id, JSON.stringify(op.effects), "Layer Style " + name);
        return;
      }
      case "tiff_import": {
        e.tiff_import(op.x ?? 0, op.y ?? 0, Buffer.from(op.tiff, "base64"));
        return;
      }
      case "text_meta": e.text_meta(this.idForIndex(op.index), JSON.stringify(op.text), "Text Spans"); return;
      case "mask_bake": e.mask_bake("Apply Layer Mask"); return;
      case "mask_set": e.mask_set(BigInt(op.x), BigInt(op.y), op.value, "Paint Mask"); return;
      case "mask_dab": e.set_active_layer(this.idForIndex(op.index)); e.mask_dab(op.x, op.y, op.radius, op.hardness, op.alpha, op.value, op.empty ?? 255, "Paint Mask"); return;
      case "mask_fill": e.set_active_layer(this.idForIndex(op.index)); e.mask_fill_from_selection(op.hideOutside !== false, 255, "Fill Mask From Selection"); return;
      case "mask_apply": e.set_active_layer(this.idForIndex(op.index)); e.apply_layer_mask("Apply Layer Mask"); return;
      case "visible": e.set_layer_visible(this.idForIndex(op.index), op.value); return;
      case "locked": e.set_layer_locked(this.idForIndex(op.index), op.value); return;
      case "blend": e.set_layer_blend(this.idForIndex(op.index), op.mode, op.label ?? "Blend Mode"); return;
      case "move": e.move_layer_relative(op.delta); return;
      case "delete": e.delete_layer(this.idForIndex(op.index)); return;
      case "duplicate": e.duplicate_layer(this.idForIndex(op.index)); return;
      case "merge_down": e.merge_down(); return;
      case "flatten": e.flatten(); return;
      case "undo": e.undo(); return;
      case "redo": e.redo(); return;
      case "rotate": e.rotate(op.turns); return;
      case "flip": e.flip(op.axis === "horizontal"); return;
      case "canvas": e.resize_canvas(op.width, op.height, op.ax, op.ay); return;
      case "crop": e.crop(op.x, op.y, op.width, op.height); return;
      case "resize": e.resize(op.width, op.height); return;
      case "patternstamp": e.pattern_dab(op.x, op.y, op.radius, op.hardness ?? 1, JSON.stringify(op.pattern), op.patternScale ?? 1); return;
      case "pencil": e.dab(op.x, op.y, op.radius, op.color, op.mode ?? "normal", true); return;
      case "dab": e.dab(op.x, op.y, op.radius, op.color, op.mode ?? "normal", op.hard ?? false); return;
      case "content_fill": e.content_aware_fill(JSON.stringify({ x: op.x, y: op.y, w: op.width, h: op.height }), "{}"); return;
      case "spotheal": e.spot_heal(JSON.stringify({ x: op.x, y: op.y, w: op.width, h: op.height })); return;
      case "patch": e.patch(op.dx, op.dy); return;
      case "clone": e.clone_stamp(op.x, op.y, op.radius, op.hardness ?? 1, op.offsetX, op.offsetY, op.alpha ?? 0.85); return;
      case "smudge": e.smudge(op.x, op.y, op.radius, op.hardness ?? 1, JSON.stringify({ fromX: op.fromX, fromY: op.fromY, strength: op.strength })); return;
      case "focus": e.focus(op.x, op.y, op.radius, op.hardness ?? 1, op.strength, JSON.stringify({ mode: op.mode })); return;
      case "sponge": e.sponge(op.x, op.y, op.radius, op.hardness ?? 1, op.amount, JSON.stringify({ mode: op.mode, vibrance: op.vibrance ?? false })); return;
      case "dodgeburn": e.dodge_burn(op.x, op.y, op.radius, op.hardness ?? 1, op.amount, JSON.stringify({ mode: op.mode, range: op.range ?? "midtones" })); return;
      case "redeye": e.red_eye(op.x, op.y, op.radius, op.hardness ?? 1, op.darken); return;
      case "bgerase": e.background_erase(op.x, op.y, op.radius, op.hardness ?? 1, op.target, op.tolerance ?? 0); return;
      case "colourreplace": e.colour_replace(op.x, op.y, op.radius, op.hardness ?? 1, op.target, op.colour, op.tolerance ?? 0); return;
      case "flood": e.flood(op.x, op.y, op.color, op.tolerance ?? 0, op.contiguous ?? true); return;
      case "save": { this.saved = e.project_json("case"); e.free(); this.engine = this.Engine.from_project_json(this.saved); return; }
      case "load": if (this.saved === null) die("no saved project"); this.newDoc(1, 1); this.engine = this.Engine.from_project_json(this.saved); return;
      case "gradient": e.gradient(op.x, op.y, op.w, op.h, JSON.stringify(op.spec)); return;
      case "erase_region": e.magic_erase(op.x, op.y, op.tolerance ?? 0, op.contiguous ?? true, op.antialias ?? true); return;
      case "wand": e.magic_wand(op.x, op.y, op.tolerance ?? 0, op.contiguous ?? true, op.antialias ?? true); return;
      case "quickselect": e.quick_select(op.x, op.y, op.tolerance ?? 32, op.mode ?? "add"); return;
      case "copy": e.clipboard_copy(op.x, op.y, op.width, op.height, op.merged ?? false); return;
      case "cut": e.clipboard_cut(op.x, op.y, op.width, op.height); return;
      case "paste": e.clipboard_paste(); return;
      case "select_all": e.select_rect(0, 0, e.width(), e.height()); return;
      case "quickmask_dab": e.selection_dab(op.x, op.y, op.radius, op.target); return;
      case "deselect": e.deselect(); return;
      case "select_rect": e.select_rect(op.x, op.y, op.width, op.height); return;
      case "select_ellipse": e.select_ellipse(op.x, op.y, op.width, op.height); return;
      case "magnetic": {
        const px = this.compositeBytes();
        const snapped = e.magnetic_snap(
          new Uint8Array(px.buffer, px.byteOffset, px.byteLength),
          op.points.flat(),
          op.radius ?? 4,
        );
        e.select_polygon(snapped, op.winding ?? "evenodd");
        return;
      }
      case "select_polygon": e.select_polygon(op.points.flat(), op.winding ?? "evenodd"); return;
      case "invertselection": e.invert_selection(); return;
      case "colourrangeselection": {
        const px = this.activePixels();
        e.colour_range_selection(
          new Uint8Array(px.buffer, px.byteOffset, px.byteLength),
          op.colour,
          op.fuzziness ?? 40,
        );
        return;
      }
      case "similarselection": {
        const px = this.activePixels();
        e.similar_selection(new Uint8Array(px.buffer, px.byteOffset, px.byteLength), op.tolerance ?? 32);
        return;
      }
      case "growselection": {
        const px = this.activePixels();
        e.grow_selection(new Uint8Array(px.buffer, px.byteOffset, px.byteLength), op.tolerance ?? 32);
        return;
      }
      case "borderselection": e.border_selection(op.width ?? 4); return;
      case "smoothselection": e.expand_selection(op.radius ?? 2); e.contract_selection(op.radius ?? 2); return;
      case "featherselection": e.feather_selection(op.radius ?? 2); return;
      case "expandselection": e.expand_selection(op.radius ?? 2); return;
      case "contractselection": e.contract_selection(op.radius ?? 2); return;
      case "refine": e.refine_selection(op.radius ?? 8, op.feather ?? 0, op.outBelow ?? 26, op.inAbove ?? 229); return;
      case "spherizefilter": e.spherize(op.x, op.y, op.w, op.h, op.amount ?? 50, op.mode ?? "spherize"); return;
      case "motionblurfilter": e.motion_blur(op.x, op.y, op.w, op.h, op.angleDeg ?? 0, op.distance ?? 12); return;
      case "simpleadjust": e.simple_adjust(op.x, op.y, op.w, op.h, op.kind, op.amount ?? 0); return;
      case "adjustment": e.adjust(op.x, op.y, op.w, op.h, op.kind, op.amount ?? (op.kind === "posterize" ? 4 : op.kind === "threshold" ? 128 : 0)); return;
      case "noisefilter": e.classic_filter(op.x, op.y, op.w, op.h, "noise", op.amount ?? 25); return;
      case "classicfilter": e.classic_filter(op.x, op.y, op.w, op.h, op.kind, op.amount ?? (op.kind === "blur" ? 4 : 50)); return;
      case "pixelatefilter": e.pixelate(op.x, op.y, op.w, op.h, op.amount ?? 8); return;
      case "ripplefilter": e.ripple(op.x, op.y, op.w, op.h, op.amount ?? 10, op.wavelength ?? 30, op.phase ?? 0); return;
      case "polarcoordinatesfilter": e.polar_coordinates(op.x, op.y, op.w, op.h, op.mode === "polar-to-rect" ? "polar-to-rect" : "rect-to-polar"); return;
      case "wavefilter": e.wave(op.x, op.y, op.w, op.h, op.amplitude ?? 10, op.wavelength ?? 60, op.phase ?? 0); return;
      case "radialblurfilter": e.radial_blur(op.x, op.y, op.w, op.h, op.amount ?? 30, op.mode === "spin" ? "spin" : "zoom"); return;
      case "twirlfilter": e.twirl(op.x, op.y, op.w, op.h, op.angleDeg ?? 120); return;
      case "lensflarefilter": e.lens_flare(op.x, op.y, op.w, op.h, op.cx, op.cy, op.brightness ?? 100); return;
      case "oilpaintfilter": e.oil_paint(op.x, op.y, op.w, op.h, op.radius ?? 4, op.levels ?? 12); return;
      case "cloudsfilter": e.clouds(op.x, op.y, op.w, op.h, JSON.stringify({ seed: op.seed ?? 8, opacity: op.opacity ?? 1, mode: op.mode === "difference" ? "difference" : "clouds" })); return;
      case "tracecontourfilter": e.trace_contour(op.x, op.y, op.w, op.h, op.level ?? 128); return;
      case "findedgesfilter": e.find_edges(op.x, op.y, op.w, op.h); return;
      case "embossfilter": e.emboss(op.x, op.y, op.w, op.h, op.angleDeg ?? 135, op.height ?? 3, op.amount ?? 100); return;
      case "crystallizefilter": e.crystallize(op.x, op.y, op.w, op.h, op.cell ?? 10); return;
      case "highpassfilter": e.high_pass(op.x, op.y, op.w, op.h, op.radius ?? 4); return;
      case "minmaxfilter": e.min_max(op.x, op.y, op.w, op.h, op.radius ?? 1, op.mode ?? "maximum"); return;
      case "offsetfilter": e.offset_filter(op.x, op.y, op.w, op.h, op.dx ?? 0, op.dy ?? 0); return;
      case "solarize": e.solarize(op.x, op.y, op.w, op.h, op.threshold ?? 128); return;
      case "dustscratches": e.dust_scratches(op.x, op.y, op.w, op.h, op.radius ?? 1); return;
      case "medianfilter": e.median_filter(op.x, op.y, op.w, op.h, op.radius ?? 1); return;
      case "boxblur": e.box_blur(op.x, op.y, op.w, op.h, op.radius, op.iterations ?? 2); return;
      case "transform": e.transform(JSON.stringify({ angleDeg: op.angleDeg ?? 0, scaleX: op.scaleX ?? 1, scaleY: op.scaleY ?? 1, dx: op.dx ?? 0, dy: op.dy ?? 0 })); return;
      case "full_transform": e.full_transform(JSON.stringify(op)); return;
      case "full_transform_selection": e.full_transform_selection(JSON.stringify(op)); return;
      case "perspective": e.perspective(op.quad.flat(), op.width, op.height); return;
      case "erase_selection": e.clear_selection(); return;
      case "trim": e.trim(op.tolerance ?? 0); return;
      case "shape": e.shape(JSON.stringify(op.spec)); return;
      case "fill_plane": e.fill_plane(JSON.stringify(op.rect), JSON.stringify(op.color), op.opacity ?? null, op.mode ?? null); return;
      case "move_pixels": e.move_pixels(op.dx, op.dy); return;
      case "psd_roundtrip":
        return;
      default: die(`unknown op ${op.op}`);
    }
  }
}

const scenario = JSON.parse(readFileSync(scenarioPath, "utf8"));
let backend;
if (backendName === "ts") {
  const [document, io, imageops, resize, paint, mask, magnetic, patch, heal, smart, effects, tiff, retouch, bgerase, colourreplace, flood, gradient, shapes, mv, psdexport, psd, agpsd, plane, refine, selectops, perspective, transform, filters2, filter, adjust, layerops, textmap, sample, tile] = await Promise.all([
    import(new URL("../src/engine/document.ts", import.meta.url)),
    import(new URL("../src/engine/io.ts", import.meta.url)),
    import(new URL("../src/engine/imageops.ts", import.meta.url)),
    import(new URL("../src/engine/resize.ts", import.meta.url)),
    import(new URL("../src/engine/paint.ts", import.meta.url)),
    import(new URL("../src/engine/mask.ts", import.meta.url)),
    import(new URL("../src/engine/magnetic.ts", import.meta.url)),
    import(new URL("../src/engine/patch.ts", import.meta.url)),
    import(new URL("../src/engine/heal.ts", import.meta.url)),
    import(new URL("../src/engine/smart.ts", import.meta.url)),
    import(new URL("../src/engine/effects.ts", import.meta.url)),
    import(new URL("../src/engine/tiff.ts", import.meta.url)),
    import(new URL("../src/engine/retouch.ts", import.meta.url)),
    import(new URL("../src/engine/bgerase.ts", import.meta.url)),
    import(new URL("../src/engine/colourreplace.ts", import.meta.url)),
    import(new URL("../src/engine/flood.ts", import.meta.url)),
    import(new URL("../src/engine/gradient.ts", import.meta.url)),
    import(new URL("../src/engine/shapes.ts", import.meta.url)),
    import(new URL("../src/engine/move.ts", import.meta.url)),
    import(new URL("../src/engine/psdexport.ts", import.meta.url)),
    import(new URL("../src/engine/psd.ts", import.meta.url)),
    import(new URL("../src/engine/tests/agpsd.ts", import.meta.url)),
    import(new URL("../src/engine/plane.ts", import.meta.url)),
    import(new URL("../src/engine/refine.ts", import.meta.url)),
    import(new URL("../src/engine/selectops.ts", import.meta.url)),
    import(new URL("../src/engine/perspective.ts", import.meta.url)),
    import(new URL("../src/engine/transform.ts", import.meta.url)),
    import(new URL("../src/engine/filters2.ts", import.meta.url)),
    import(new URL("../src/engine/filter.ts", import.meta.url)),
    import(new URL("../src/engine/adjust.ts", import.meta.url)),
    import(new URL("../src/ui/layerops.ts", import.meta.url)),
    import(new URL("../src/engine/textmap.ts", import.meta.url)),
    import(new URL("../src/engine/sample.ts", import.meta.url)),
    import(new URL("../src/engine/tile.ts", import.meta.url)),
  ]);
  const modules = { document, io, imageops, resize, paint, mask, magnetic, patch, heal, retouch, bgerase, colourreplace, flood, gradient, shapes, psdexport, psd, agpsd, plane, move: mv, refine, selectops, perspective, transform, filters2, filter, adjust, layerops, smart, effects, tiff, textmap, sample, tile };
  backend = new TsBackend(modules);
} else {
  const wasm = await import(new URL("../rust/guazzo-wasm/pkg/guazzo_wasm.js", import.meta.url));
  const { Engine } = wasm;
  const [psdexport, psd, agpsd, io, flood] = await Promise.all([
    import(new URL("../src/engine/psdexport.ts", import.meta.url)),
    import(new URL("../src/engine/psd.ts", import.meta.url)),
    import(new URL("../src/engine/tests/agpsd.ts", import.meta.url)),
    import(new URL("../src/engine/io.ts", import.meta.url)),
    import(new URL("../src/engine/flood.ts", import.meta.url)),
  ]);
  backend = new WasmBackend(Engine, { psdexport, psd, agpsd, io, flood, tiff: wasm });
}

const lines = [`GuazzoEngineCases v1 ${scenario.name ?? "scenario"}`];
scenario.steps.forEach((op, i) => {
  backend.run(op);
  const project = JSON.parse(backend.projectJson());
  const layers = flattenProjectLayers(project.layers)
    .map((l) => `${l.depth}:${l.name}:${l.kind ?? "pixel"}:${l.visible ? 1 : 0}:${l.locked ? 1 : 0}:${l.blendMode}`)
    .join("|");
  lines.push(
    `${String(i).padStart(3, "0")} ${JSON.stringify(op)} size=${backend.size()} ` +
      `layers=${layers} active=${backend.activeIndex()} ` +
      `hash=${sha256(backend.compositeBytes())} history=${JSON.stringify(backend.labels())}` +
      (op.op === "psd_roundtrip" ? ` psd=${backend.psdRoundtrip()}` : ""),
  );
});
process.stdout.write(`${lines.join("\n")}\n`);
