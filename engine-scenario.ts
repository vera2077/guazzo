// Deterministic scenario oracle for the rust-anything whole-app recording.
// Mirrors the TypeScript path of scripts/engine-cli.mjs so the bridge can record
// `runScenario` against the real browser engine classes.
import { createHash } from "node:crypto";
import { Document, bakeLayerMask, cloneLayerContents, createLayerMask, fillMaskFromSelection, mergeLayerInto, paintMaskDab, setMaskAt } from "./src/engine/document.ts";
import { serializeProject, deserializeProject } from "./src/engine/io.ts";
import { rotate90, rotate180, flip, trimBounds } from "./src/engine/imageops.ts";
import { cropDocument, canvasResizeDocument, resizeDocument } from "./src/engine/resize.ts";
import { stampDab } from "./src/engine/paint.ts";
import { eraseRegion, floodFill, magicWand, sampleGrid } from "./src/engine/flood.ts";
import { fillGradient } from "./src/engine/gradient.ts";
import { smartSourceFromGrid } from "./src/engine/smart.ts";
import { decodeTiff } from "./src/engine/tiff.ts";
import { normalizeLayerEffects } from "./src/engine/effects.ts";
import { drawShape } from "./src/engine/shapes.ts";
import { SelectionMask, clearMasked } from "./src/engine/mask.ts";
import { perspectiveCrop } from "./src/engine/perspective.ts";
import { refineSelection } from "./src/engine/refine.ts";
import { snapToEdges } from "./src/engine/magnetic.ts";
import { borderSelection, colourRangeSelection, contractSelection, expandSelection, featherSelection, growSelection, similarSelection, smoothSelection } from "./src/engine/selectops.ts";
import { snapshotGrid, applyLayerMove } from "./src/engine/move.ts";
import { buildPsdForExport } from "./src/engine/psdexport.ts";
import { fillPlane } from "./src/engine/plane.ts";
import { psdToDocument } from "./src/engine/psd.ts";
import { loadAgPsd } from "./src/engine/tests/agpsd.ts";
import { replaceColourDab } from "./src/engine/colourreplace.ts";
import { backgroundEraseDab } from "./src/engine/bgerase.ts";
import { cloneDab, dodgeBurnDab, focusDab, redEyeDab, smudgeDab, spongeDab } from "./src/engine/retouch.ts";
import { patchFromOffset } from "./src/engine/patch.ts";
import { contentAwareFill, spotHeal } from "./src/engine/heal.ts";
import { transformLayer, gridBBox } from "./src/engine/transform.ts";
import { emptySample, samplePremul, straightRGB } from "./src/engine/sample.ts";
import { TileGrid } from "./src/engine/tile.ts";
import { recipeAfterTransform } from "./src/engine/textmap.ts";
import { boxBlur, clouds, crystallize, dustScratches, emboss, findEdges, highPass, lensFlare, medianFilter, minMax, offsetFilter, oilPaint, motionBlur, polarCoordinates, radialBlur, ripple, solarize, spherize, traceContour, twirl, wave } from "./src/engine/filters2.ts";
import { applyFilter } from "./src/engine/filter.ts";
import { applyAdjustment } from "./src/engine/adjust.ts";
import { addGroupNode, groupLayerNode, nextGroupName, ungroupLayerNode } from "./src/ui/layerops.ts";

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
class MirrorHistory {
  entries: any[] = [];
  position = 0;
  reset() { this.entries = []; this.position = 0; }
  push(label: string, before: any, after: any) {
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

const sha256 = (bytes: Uint8Array) => createHash("sha256").update(bytes).digest("hex");

function flattenProjectLayers(list: any[], depth = 0, out: any[] = []) {
  for (const layer of list) {
    out.push({ ...layer, depth });
    if (Array.isArray(layer.children)) flattenProjectLayers(layer.children, depth + 1, out);
  }
  return out;
}

function clipRect(doc: any, selection: SelectionMask | null) {
  const b = selection?.bbox();
  if (b) return { x: b.x, y: b.y, w: b.w, h: b.h };
  return { x: 0, y: 0, w: doc.width, h: doc.height };
}

function copyPixels(doc: any, active: any, r: { x: number; y: number; w: number; h: number }, merged: boolean, selection: SelectionMask | null) {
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

function cropRGBA(data: Uint8ClampedArray, sourceW: number, sx: number, sy: number, w: number, h: number) {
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

function psdRoundtripSummary(doc: any): string {
  const ag = loadAgPsd();
  const { psd } = buildPsdForExport(doc, "Flattened");
  const bytes = new Uint8Array(ag.writePsd(psd, { generateThumbnail: false }));
  const parsed: any = ag.readPsd(bytes, { useImageData: true });
  const imported: any = psdToDocument(parsed);
  const project = JSON.parse(JSON.stringify(serializeProject(imported, "case")));
  const layers = flattenProjectLayers(project.layers)
    .map((l) => `${l.depth}:${l.name}:${l.kind ?? "pixel"}:${l.visible ? 1 : 0}:${l.locked ? 1 : 0}:${l.blendMode}`)
    .join("|");
  const pixels = imported.composite();
  const hash = sha256(new Uint8Array(pixels.buffer, pixels.byteOffset, pixels.byteLength));
  return `${imported.width}x${imported.height}:${layers}:${hash}`;
}

class TsBackend {
  history = new MirrorHistory();
  doc: any = null;
  active: any = null;
  saved: string | null = null;
  selection: SelectionMask | null = null;
  clip: { w: number; h: number; data: Uint8ClampedArray } | null = null;

  newDoc(width: number, height: number) {
    this.doc = new Document(width, height);
    this.active = this.doc.addBackground("Background");
    this.history.reset();
    this.selection = null;
    this.clip = null;
  }

  projectJson() { return JSON.stringify(serializeProject(this.doc, "case")); }
  psdRoundtrip() { return psdRoundtripSummary(this.doc); }

  compositeBytes() {
    const pixels = this.doc.composite();
    return new Uint8Array(pixels.buffer, pixels.byteOffset, pixels.byteLength);
  }

  size() { return `${this.doc.width}x${this.doc.height}`; }
  activeIndex() { return this.doc.allLayers().indexOf(this.active); }
  labels() { return this.history.labels(); }

  layerAt(index: number) {
    const all = this.doc.allLayers();
    if (!Number.isInteger(index) || index < 0 || index >= all.length) {
      throw new Error(`layer index ${index} out of range`);
    }
    return all[index];
  }

  restore(state: any) {
    const loaded = deserializeProject(JSON.parse(state.json));
    this.doc = loaded.doc;
    const all = this.doc.allLayers();
    this.active = all[state.active] ?? all[0];
  }

  record(label: string, before: string, beforeActive: number) {
    this.history.push(label, { json: before, active: beforeActive }, {
      json: this.projectJson(), active: this.activeIndex(),
    });
  }

  run(op: any) {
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
        const { group } = addGroupNode(this.doc, parent, at + 1);
        this.active = group;
        this.record("New Group", before, beforeActive);
        return;
      }
      case "group_layer": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const { group } = groupLayerNode(this.doc, this.layerAt(op.index));
        this.active = group;
        this.record("Group Layers", before, beforeActive);
        return;
      }
      case "ungroup": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const { children } = ungroupLayerNode(this.doc, this.layerAt(op.index));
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
        const source = smartSourceFromGrid(layer.grid);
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
        layer.effects = normalizeLayerEffects(op.effects);
        this.record("Layer Style " + layer.name, before, beforeActive);
        return;
      }
      case "tiff_import": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const bytes = Uint8Array.from(Buffer.from(op.tiff, "base64"));
        const img = decodeTiff(bytes);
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
        const mask = createLayerMask(w, h);
        for (let y = 0; y < h; y++) {
          for (let x = 0; x < w; x++) setMaskAt(mask, x, y, x < w / 2 ? 255 : 0);
        }
        layer.mask = mask;
        layer.maskHide = false;
        bakeLayerMask(layer, w, h);
        this.record("Apply Layer Mask", before, beforeActive);
        return;
      }
      case "mask_set": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const layer = this.layerAt(op.index);
        if (!layer.mask) layer.mask = createLayerMask(this.doc.width, this.doc.height);
        setMaskAt(layer.mask, op.x, op.y, op.value);
        this.record("Paint Mask", before, beforeActive);
        return;
      }
      case "mask_dab": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const layer = this.layerAt(op.index);
        if (!layer.mask) layer.mask = createLayerMask(this.doc.width, this.doc.height);
        paintMaskDab(layer.mask, { x: op.x, y: op.y, radius: op.radius, hardness: op.hardness, alpha: op.alpha, value: op.value }, op.empty ?? 255);
        this.record("Paint Mask", before, beforeActive);
        return;
      }
      case "mask_fill": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const layer = this.layerAt(op.index);
        if (!layer.mask) layer.mask = createLayerMask(this.doc.width, this.doc.height);
        if (this.selection) fillMaskFromSelection(layer.mask, this.selection, op.hideOutside !== false, 255);
        this.record("Fill Mask From Selection", before, beforeActive);
        return;
      }
      case "mask_apply": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const layer = this.layerAt(op.index);
        if (layer.mask) bakeLayerMask(layer, this.doc.width, this.doc.height);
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
        cloneLayerContents(this.doc, src, copy);
        this.doc.moveLayer(copy, op.index + 1);
        this.active = copy;
        this.record("Duplicate Layer", before, beforeActive);
        return;
      }
      case "merge_down": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        if (beforeActive <= 0) throw new Error("cannot merge a bottom layer");
        const src = this.layerAt(beforeActive);
        const dst = this.layerAt(beforeActive - 1);
        mergeLayerInto(src, dst);
        this.doc.removeLayer(src);
        this.active = dst;
        this.record("Merge Down", before, beforeActive);
        return;
      }
      case "flatten": {
        const pixels = this.doc.composite();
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
        this.doc = op.turns === 2 ? rotate180(this.doc) : rotate90(this.doc, op.turns === -1 ? -1 : 1);
        const all = this.doc.allLayers();
        this.active = all[all.length - 1];
        this.history.reset();
        return;
      }
      case "flip": {
        this.doc = flip(this.doc, op.axis);
        const all = this.doc.allLayers();
        this.active = all[all.length - 1];
        this.history.reset();
        return;
      }
      case "canvas": {
        this.doc = canvasResizeDocument(this.doc, op.width, op.height, op.ax, op.ay);
        const all = this.doc.allLayers();
        this.active = all[all.length - 1];
        this.history.reset();
        return;
      }
      case "resize": {
        this.doc = resizeDocument(this.doc, op.width, op.height);
        const all = this.doc.allLayers();
        this.active = all[all.length - 1];
        this.history.reset();
        return;
      }
      case "crop": {
        this.doc = cropDocument(this.doc, op.x, op.y, op.width, op.height);
        const all = this.doc.allLayers();
        this.active = all[all.length - 1];
        this.history.reset();
        return;
      }
      case "patternstamp": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        stampDab(this.active.grid, {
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
        stampDab(this.active.grid, {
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
        stampDab(this.active.grid, {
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
      case "content_fill": {
        if (!this.selection) throw new Error("no selection");
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const touched = contentAwareFill(this.active.grid, {
          x: op.x,
          y: op.y,
          w: op.width,
          h: op.height,
        }, this.selection);
        if (touched) this.record("Smart Fill", before, beforeActive);
        return;
      }
      case "spotheal": {
        if (!this.selection) throw new Error("no selection");
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const touched = spotHeal(this.active.grid, {
          x: op.x,
          y: op.y,
          w: op.width,
          h: op.height,
        }, this.selection);
        if (touched) this.record("Spot Healing", before, beforeActive);
        return;
      }
      case "patch": {
        if (!this.selection) throw new Error("no selection");
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const touched = patchFromOffset(this.active.grid, this.selection, op.dx, op.dy);
        if (touched) this.record("Patch", before, beforeActive);
        return;
      }
      case "clone": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        cloneDab(this.active.grid, {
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
        smudgeDab(this.active.grid, {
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
        focusDab(this.active.grid, {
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
        spongeDab(this.active.grid, {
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
        dodgeBurnDab(this.active.grid, {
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
        redEyeDab(this.active.grid, {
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
        backgroundEraseDab(this.active.grid, op.x, op.y, {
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
        replaceColourDab(this.active.grid, op.x, op.y, {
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
        floodFill(this.active.grid, op.x, op.y, { r, g, b, a }, {
          tolerance: op.tolerance ?? 0,
          contiguous: op.contiguous ?? true,
        });
        this.record("Paint Bucket", before, beforeActive);
        return;
      }
      case "gradient": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        fillGradient(this.active.grid, op.x, op.y, op.w, op.h, op.spec);
        this.record(`Gradient ${op.spec.kind}`, before, beforeActive);
        return;
      }
      case "erase_region": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const px = sampleGrid(this.active.grid, this.doc.width, this.doc.height);
        eraseRegion(this.active.grid, px, this.doc.width, this.doc.height, op.x, op.y, {
          tolerance: op.tolerance ?? 0,
          contiguous: op.contiguous ?? true,
          antialias: op.antialias ?? true,
          clip: this.selection ?? undefined,
        });
        this.record("Magic Eraser", before, beforeActive);
        return;
      }
      case "wand": {
        const px = sampleGrid(this.active.grid, this.doc.width, this.doc.height);
        const found = magicWand(px, this.doc.width, this.doc.height, op.x, op.y, {
          tolerance: op.tolerance ?? 0,
          contiguous: op.contiguous ?? true,
          antialias: op.antialias ?? true,
        });
        if (!found) throw new Error("wand: nothing selected");
        this.selection = found.mask;
        return;
      }
      case "quickselect": {
        const px = sampleGrid(this.active.grid, this.doc.width, this.doc.height);
        const ix = Math.round(op.x), iy = Math.round(op.y);
        const found = magicWand(px, this.doc.width, this.doc.height, ix, iy, {
          tolerance: op.tolerance ?? 32,
          contiguous: true,
          antialias: true,
        });
        if (!found) throw new Error("quickselect: nothing selected");
        if (!this.selection) this.selection = new SelectionMask(this.doc.width, this.doc.height);
        const mode = op.mode === "subtract" ? "subtract" : "add";
        const box = found.bbox;
        for (let yy = box.y; yy < box.y + box.h; yy++) {
          for (let xx = box.x; xx < box.x + box.w; xx++) {
            const a = found.mask.alphaAt(xx, yy);
            if (a === 0) continue;
            const prev = this.selection.alphaAt(xx, yy);
            if (mode === "subtract") {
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
        this.clip = { w: r.w, h: r.h, data: copyPixels(this.doc, this.active, r, op.merged ?? false, this.selection) };
        return;
      }
      case "cut": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const r = clipRect(this.doc, this.selection);
        this.clip = { w: r.w, h: r.h, data: copyPixels(this.doc, this.active, r, false, this.selection) };
        if (this.selection) clearMasked(this.active.grid, this.selection);
        else this.active.grid.fillRect(r.x, r.y, r.w, r.h, [0, 0, 0, 0]);
        this.record("Cut", before, beforeActive);
        return;
      }
      case "paste": {
        if (!this.clip) throw new Error("no clipboard");
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const w = Math.min(this.clip.w, this.doc.width);
        const h = Math.min(this.clip.h, this.doc.height);
        const x = (this.doc.width - w) >> 1;
        const y = (this.doc.height - h) >> 1;
        const sx = Math.max(0, (this.clip.w - w) >> 1);
        const sy = Math.max(0, (this.clip.h - h) >> 1);
        const layer = this.doc.addLayer(`Pasted ${this.clip.w} × ${this.clip.h}`);
        layer.grid.writeRect(x, y, w, h, cropRGBA(this.clip.data, this.clip.w, sx, sy, w, h));
        this.active = layer;
        this.record("Add Layer", before, beforeActive);
        return;
      }
      case "select_all": {
        this.selection = new SelectionMask(this.doc.width, this.doc.height);
        this.selection.selectRect(0, 0, this.doc.width, this.doc.height);
        return;
      }
      case "quickmask_dab": {
        if (!this.selection) this.selection = new SelectionMask(this.doc.width, this.doc.height);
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
        this.selection = new SelectionMask(this.doc.width, this.doc.height);
        this.selection.selectRect(op.x, op.y, op.width, op.height);
        return;
      }
      case "select_ellipse": {
        this.selection = new SelectionMask(this.doc.width, this.doc.height);
        this.selection.selectEllipse(op.x, op.y, op.width, op.height);
        return;
      }
      case "magnetic": {
        const pts = op.points.map((p: number[]) => ({ x: p[0]!, y: p[1]! }));
        const snapped = snapToEdges(
          this.doc.composite(),
          this.doc.width,
          this.doc.height,
          pts,
          op.radius ?? 4,
        );
        const m = new SelectionMask(this.doc.width, this.doc.height);
        m.selectPolygon(snapped.map((p) => [p.x, p.y] as [number, number]), op.winding ?? "evenodd");
        this.selection = m;
        return;
      }
      case "select_polygon": {
        this.selection = new SelectionMask(this.doc.width, this.doc.height);
        const pts = (op.points as [number, number][]).map(([x, y]) => [x, y] as [number, number]);
        this.selection.selectPolygon(pts, op.winding ?? "evenodd");
        return;
      }
      case "invertselection": {
        if (!this.selection) throw new Error("no selection");
        this.selection.invert();
        return;
      }
      case "colourrangeselection": {
        const px = sampleGrid(this.active.grid, this.doc.width, this.doc.height);
        this.selection = colourRangeSelection(
          px,
          this.doc.width,
          this.doc.height,
          op.colour,
          op.fuzziness ?? 40,
        );
        return;
      }
      case "similarselection": {
        if (!this.selection) throw new Error("no selection");
        this.selection = similarSelection(
          this.selection,
          sampleGrid(this.active.grid, this.doc.width, this.doc.height),
          this.doc.width,
          this.doc.height,
          op.tolerance ?? 32,
        );
        return;
      }
      case "growselection": {
        if (!this.selection) throw new Error("no selection");
        const px = sampleGrid(this.active.grid, this.doc.width, this.doc.height);
        this.selection = growSelection(
          this.selection,
          px,
          this.doc.width,
          this.doc.height,
          op.tolerance ?? 32,
        );
        return;
      }
      case "borderselection": {
        if (!this.selection) throw new Error("no selection");
        this.selection = borderSelection(this.selection, op.width ?? 4);
        return;
      }
      case "smoothselection": {
        if (!this.selection) throw new Error("no selection");
        this.selection = smoothSelection(this.selection, op.radius ?? 2);
        return;
      }
      case "featherselection": {
        if (!this.selection) throw new Error("no selection");
        this.selection = featherSelection(this.selection, op.radius ?? 2);
        return;
      }
      case "expandselection": {
        if (!this.selection) throw new Error("no selection");
        this.selection = expandSelection(this.selection, op.radius ?? 2);
        return;
      }
      case "contractselection": {
        if (!this.selection) throw new Error("no selection");
        this.selection = contractSelection(this.selection, op.radius ?? 2);
        return;
      }
      case "refine": {
        if (!this.selection) throw new Error("no selection");
        const px = sampleGrid(this.active.grid, this.doc.width, this.doc.height);
        this.selection = refineSelection(
          this.selection,
          px,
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
        spherize(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.amount ?? 50, mode);
        this.record(mode === "pinch" ? "Pinch" : "Spherize", before, beforeActive);
        return;
      }
      case "motionblurfilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        motionBlur(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.angleDeg ?? 0, op.distance ?? 12);
        this.record("Motion Blur", before, beforeActive);
        return;
      }
      case "simpleadjust": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const kind = op.kind as "brightness" | "contrast" | "saturation" | "hue";
        const amount = op.amount ?? 0;
        applyAdjustment(this.active.grid, op.x, op.y, op.w, op.h, { kind, amount });
        const label = kind === "brightness" ? "Brightness" : kind === "contrast" ? "Contrast" : kind === "saturation" ? "Saturation" : "Hue";
        this.record(label, before, beforeActive);
        return;
      }
      case "adjustment": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const kind = op.kind as "invert" | "posterize" | "threshold" | "grayscale";
        const amount = op.amount ?? (kind === "posterize" ? 4 : kind === "threshold" ? 128 : 0);
        applyAdjustment(this.active.grid, op.x, op.y, op.w, op.h, { kind, amount });
        const label = kind === "invert" ? "Invert" : kind === "grayscale" ? "Grayscale" : `${kind === "posterize" ? "Posterize" : "Threshold"} ${Math.round(amount)}`;
        this.record(label, before, beforeActive);
        return;
      }
      case "noisefilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        applyFilter(this.active.grid, op.x, op.y, op.w, op.h, { kind: "noise", amount: op.amount ?? 25 });
        this.record("Add Noise", before, beforeActive);
        return;
      }
      case "classicfilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const kind = op.kind as "blur" | "sharpen" | "unsharp";
        const amount = op.amount ?? (kind === "blur" ? 4 : 50);
        applyFilter(this.active.grid, op.x, op.y, op.w, op.h, { kind, amount });
        this.record(kind === "blur" ? "Gaussian Blur" : kind === "sharpen" ? "Sharpen" : "Unsharp Mask", before, beforeActive);
        return;
      }
      case "pixelatefilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        applyFilter(this.active.grid, op.x, op.y, op.w, op.h, { kind: "pixelate", amount: op.amount ?? 8 });
        this.record("Pixelate", before, beforeActive);
        return;
      }
      case "ripplefilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        ripple(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.amount ?? 10, op.wavelength ?? 30, op.phase ?? 0);
        this.record("Ripple", before, beforeActive);
        return;
      }
      case "polarcoordinatesfilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const mode = op.mode === "polar-to-rect" ? "polar-to-rect" : "rect-to-polar";
        polarCoordinates(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, mode);
        this.record("Polar Coordinates", before, beforeActive);
        return;
      }
      case "wavefilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        wave(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.amplitude ?? 10, op.wavelength ?? 60, op.phase ?? 0);
        this.record("Wave", before, beforeActive);
        return;
      }
      case "radialblurfilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const mode = op.mode === "spin" ? "spin" : "zoom";
        radialBlur(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.amount ?? 30, mode);
        this.record(mode === "spin" ? "Radial Blur (spin)" : "Radial Blur (zoom)", before, beforeActive);
        return;
      }
      case "twirlfilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        twirl(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.angleDeg ?? 120);
        this.record("Twirl", before, beforeActive);
        return;
      }
      case "lensflarefilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        lensFlare(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.cx, op.cy, op.brightness ?? 100);
        this.record("Lens Flare", before, beforeActive);
        return;
      }
      case "oilpaintfilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        oilPaint(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.radius ?? 4, op.levels ?? 12);
        this.record("Oil Paint", before, beforeActive);
        return;
      }
      case "cloudsfilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const mode = op.mode === "difference" ? "difference" : "clouds";
        clouds(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.seed ?? 8, op.opacity ?? 1, mode);
        this.record(mode === "difference" ? "Difference Clouds" : "Clouds", before, beforeActive);
        return;
      }
      case "tracecontourfilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        traceContour(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.level ?? 128);
        this.record("Trace Contour", before, beforeActive);
        return;
      }
      case "findedgesfilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        findEdges(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h });
        this.record("Find Edges", before, beforeActive);
        return;
      }
      case "embossfilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        emboss(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.angleDeg ?? 135, op.height ?? 3, op.amount ?? 100);
        this.record("Emboss", before, beforeActive);
        return;
      }
      case "crystallizefilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        crystallize(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.cell ?? 10);
        this.record("Crystallize", before, beforeActive);
        return;
      }
      case "highpassfilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        highPass(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.radius ?? 4);
        this.record("High Pass", before, beforeActive);
        return;
      }
      case "minmaxfilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        const mode = op.mode === "maximum" ? "maximum" : "minimum";
        minMax(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.radius ?? 1, mode);
        this.record(mode === "maximum" ? "Maximum" : "Minimum", before, beforeActive);
        return;
      }
      case "offsetfilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        offsetFilter(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.dx ?? 0, op.dy ?? 0);
        this.record("Offset", before, beforeActive);
        return;
      }
      case "solarize": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        solarize(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.threshold ?? 128);
        this.record("Solarize", before, beforeActive);
        return;
      }
      case "dustscratches": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        dustScratches(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.radius ?? 1);
        this.record("Dust & Scratches", before, beforeActive);
        return;
      }
      case "medianfilter": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        medianFilter(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.radius ?? 1);
        this.record("Median", before, beforeActive);
        return;
      }
      case "boxblur": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        boxBlur(this.active.grid, { x: op.x, y: op.y, w: op.w, h: op.h }, op.radius, op.iterations ?? 2);
        this.record("Box Blur", before, beforeActive);
        return;
      }
      case "transform": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        transformLayer(this.active, {
          angleDeg: op.angleDeg ?? 0,
          scaleX: op.scaleX ?? 1,
          scaleY: op.scaleY ?? 1,
          dx: op.dx ?? 0,
          dy: op.dy ?? 0,
        });
        this.record("Transform", before, beforeActive);
        return;
      }
      case "full_transform": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        fullTransformLayer(this.active, op, gridBBox, { emptySample, samplePremul, straightRGB }, recipeAfterTransform);
        this.record("Full Transform", before, beforeActive);
        return;
      }
      case "full_transform_selection": {
        if (!this.selection) throw new Error("no selection");
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        fullTransformSelection(this.active, this.selection, op, gridBBox, { emptySample, samplePremul, straightRGB }, TileGrid);
        this.record("Full Transform Selection", before, beforeActive);
        return;
      }
      case "perspective": {
        const result = perspectiveCrop(this.doc, op.quad, op.width, op.height);
        this.doc = result.doc;
        const all = this.doc.allLayers();
        this.active = all[all.length - 1];
        this.history.reset();
        return;
      }
      case "erase_selection": {
        if (!this.selection) throw new Error("no selection");
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        clearMasked(this.active.grid, this.selection);
        this.record("Delete", before, beforeActive);
        return;
      }
      case "trim": {
        const pixels = this.doc.composite();
        const box = trimBounds(
          new Uint8ClampedArray(pixels.buffer, pixels.byteOffset, pixels.byteLength),
          this.doc.width, this.doc.height, op.tolerance ?? 0,
        );
        if (box) this.doc = cropDocument(this.doc, box.x, box.y, box.w, box.h);
        const all = this.doc.allLayers();
        this.active = all[all.length - 1];
        this.history.reset();
        return;
      }
      case "save": {
        this.saved = this.projectJson();
        this.history.reset();
        return;
      }
      case "load": {
        if (this.saved === null) throw new Error("no saved project");
        this.doc = deserializeProject(JSON.parse(this.saved)).doc;
        const all = this.doc.allLayers();
        this.active = all[all.length - 1];
        this.history.reset();
        return;
      }
      case "shape": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        drawShape(this.active.grid, op.spec);
        this.record(`Shape ${op.spec.kind}`, before, beforeActive);
        return;
      }
      case "fill_plane": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        fillPlane(this.active.grid, op.rect, op.color, {
          opacity: op.opacity,
          mode: op.mode,
        });
        this.record("Fill", before, beforeActive);
        return;
      }
      case "move_pixels": {
        const before = this.projectJson();
        const beforeActive = this.activeIndex();
        applyLayerMove(this.active.grid, snapshotGrid(this.active.grid), op.dx, op.dy);
        this.record("Nudge", before, beforeActive);
        return;
      }
      case "psd_roundtrip":
        return;
      default:
        throw new Error(`unknown op ${op.op}`);
    }
  }
}

/** Run a scenario and return the canonical, byte-comparable transcript. */
export function runScenario(scenarioJson: string): string {
  const scenario = JSON.parse(scenarioJson);
  const backend = new TsBackend();
  const lines = [`GuazzoEngineCases v1 ${scenario.name ?? "scenario"}`];
  for (const [i, op] of scenario.steps.entries()) {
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
  }
  return lines.join("\n") + "\n";
}
