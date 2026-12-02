/**
 * Flood-based tools: Magic Wand (colour selection) and Paint Bucket (fill).
 *
 * Both share one primitive — a per-pixel "is this pixel part of the region?"
 * map grown either contiguously (4-neighbour flood from the seed, like
 * Photoshop's default) or globally (every similar pixel in the layer).
 */

import { TILE, type TileGrid } from "./tile.ts";
import { SelectionMask, clearMasked, type PixelMask } from "./mask.ts";
import { Document } from "./document.ts";
import { serializeProject, deserializeProject } from "./io.ts";

export interface RegionOptions {
  /** Per-channel colour distance allowed, 0..255 (Photoshop's tolerance). */
  tolerance?: number;
  /** Grow through neighbours (true, default) or match the whole layer (false). */
  contiguous?: boolean;
}

export interface RGBA {
  r: number;
  g: number;
  b: number;
  a: number;
}

/** Read an entire layer into a w*h RGBA buffer (transparent outside the canvas). */
/** Full-document RGBA sample. Allocated once per user CLICK (wand/bucket),
 * not per pointermove — acceptable one-shot cost; the move-drag hot path
 * reuses a scratch in move.ts instead (handoff-2 N rationale). */
export function sampleGrid(grid: TileGrid, w: number, h: number): Uint8ClampedArray {
  const out = new Uint8ClampedArray(w * h * 4);
  grid.readRect(0, 0, w, h, out);
  return out;
}

/**
 * Mark every pixel similar to the seed at (sx, sy).
 * Returns a w*h map of 0/1 plus the number of matched pixels.
 */
// reusable flood stack (handoff-3 T3): quick-selection drags flood per
// pointermove dab, and a fresh Int32Array(w*h) each time was ~64 MB/event of
// GC churn at 4096². The stack is purely internal (only indices we just
// pushed are read), so a size-keyed module scratch is safe. The returned map
// is caller-visible data and deliberately stays a fresh buffer.
let floodSpans: Int32Array | null = null;

export interface RegionBBox { x: number; y: number; w: number; h: number }

export function regionMap(
  px: Uint8ClampedArray,
  w: number,
  h: number,
  sx: number,
  sy: number,
  opts: RegionOptions = {},
): { map: Uint8Array; count: number; bbox: RegionBBox | null } {
  const tolerance = Math.max(0, Math.min(255, Math.round(opts.tolerance ?? 32)));
  const contiguous = opts.contiguous !== false;
  const map = new Uint8Array(w * h);
  if (sx < 0 || sy < 0 || sx >= w || sy >= h) return { map, count: 0, bbox: null };

  const seed = (sy * w + sx) * 4;
  const sr = px[seed] ?? 0, sg = px[seed + 1] ?? 0, sb = px[seed + 2] ?? 0, sa = px[seed + 3] ?? 0;

  const like = (i: number): boolean => {
    const o = i * 4;
    const a = px[o + 3] ?? 0;
    // transparent pixels carry no colour: they match other transparent pixels
    if (sa === 0) return a === 0;
    if (a === 0) return false;
    if (Math.abs(a - sa) > tolerance) return false;
    return (
      Math.abs((px[o] ?? 0) - sr) <= tolerance &&
      Math.abs((px[o + 1] ?? 0) - sg) <= tolerance &&
      Math.abs((px[o + 2] ?? 0) - sb) <= tolerance
    );
  };

  let count = 0;
  let minX = w, minY = h, maxX = -1, maxY = -1;
  const mark = (i: number): void => {
    map[i] = 1;
    count++;
    const x = i % w, y = (i - x) / w;
    if (x < minX) minX = x;
    if (x > maxX) maxX = x;
    if (y < minY) minY = y;
    if (y > maxY) maxY = y;
  };
  if (!contiguous) {
    for (let i = 0; i < w * h; i++) {
      if (like(i)) mark(i);
    }
    return { map, count, bbox: maxX < 0 ? null : { x: minX, y: minY, w: maxX - minX + 1, h: maxY - minY + 1 } };
  }

  // Scanline flood: a stack of row spans rather than one entry per pixel.
  // At 16384² the old Int32Array(w*h) stack was ~1 GiB resident; this is
  // O(rows) in the common case and still marks every pixel exactly once.
  const start = sy * w + sx;
  if (!like(start)) return { map, count: 0, bbox: null };
  let stack = floodSpans;
  if (stack === null || stack.length < 3 * Math.max(64, Math.min(h * 2, 4096))) {
    stack = new Int32Array(3 * Math.max(64, Math.min(h * 2, 4096)));
    floodSpans = stack;
  }
  let top = 0;
  const push = (a: number, b: number, y: number): void => {
    if (top + 3 > stack!.length) {
      const grown = new Int32Array(stack!.length * 2);
      grown.set(stack!);
      stack = grown;
      floodSpans = grown;
    }
    stack![top++] = a; stack![top++] = b; stack![top++] = y;
  };
  const markRow = (x1: number, x2: number, y: number): void => {
    const row = y * w;
    for (let x = x1; x <= x2; x++) map[row + x] = 1;
    count += x2 - x1 + 1;
    if (x1 < minX) minX = x1;
    if (x2 > maxX) maxX = x2;
    if (y < minY) minY = y;
    if (y > maxY) maxY = y;
  };
  // seed span: extend across the whole contiguous run on the seed row
  let l = sx, r = sx;
  while (l > 0 && like(sy * w + l - 1) && map[sy * w + l - 1] === 0) l--;
  while (r < w - 1 && like(sy * w + r + 1) && map[sy * w + r + 1] === 0) r++;
  markRow(l, r, sy);
  push(l, r, sy);
  while (top > 0) {
    const y = stack[--top]!, x2 = stack[--top]!, x1 = stack[--top]!;
    for (const ny of [y - 1, y + 1]) {
      if (ny < 0 || ny >= h) continue;
      let x = x1;
      while (x <= x2) {
        const i = ny * w + x;
        if (map[i] !== 0 || !like(i)) { x++; continue; }
        let nl = x, nr = x;
        while (nl > 0 && map[ny * w + nl - 1] === 0 && like(ny * w + nl - 1)) nl--;
        while (nr < w - 1 && map[ny * w + nr + 1] === 0 && like(ny * w + nr + 1)) nr++;
        markRow(nl, nr, ny);
        push(nl, nr, ny);
        x = nr + 1;
      }
    }
  }
  return { map, count, bbox: maxX < 0 ? null: { x: minX, y: minY, w: maxX - minX + 1, h: maxY - minY + 1 } };
}

interface WasmWandEngine {
  magic_wand(x: number, y: number, tolerance: number, contiguous: boolean, antialias: boolean): boolean;
  selection_alpha(): Uint8Array;
  free(): void;
}

/**
 * Magic Wand through the Rust engine. The browser build preloads the WASM
 * module, so every plain click can be routed; any error falls back to the
 * original TypeScript region grow (ADR-074).
 */
function wandWithWasm(
  px: Uint8ClampedArray,
  w: number,
  h: number,
  x: number,
  y: number,
  opts: RegionOptions & { antialias?: boolean },
): { mask: SelectionMask; bbox: { x: number; y: number; w: number; h: number } } | null | undefined {
  const mod = (globalThis as Record<string, unknown>).__guazzoWasmEngineModule as
    | { Engine: { from_project_json(json: string): WasmWandEngine } }
    | undefined;
  if (!mod) return undefined;
  let engine: WasmWandEngine | null = null;
  try {
    const doc = new Document(w, h);
    const layer = doc.addLayer("Wand");
    layer.grid.writeRect(0, 0, w, h, px);
    const json = JSON.stringify(serializeProject(doc, "wand"));
    engine = mod.Engine.from_project_json(json);
    const tolerance = Math.max(0, Math.min(255, Math.round(opts.tolerance ?? 32)));
    const found = engine.magic_wand(
      Math.floor(x), Math.floor(y), tolerance,
      opts.contiguous !== false, opts.antialias !== false,
    );
    if (!found) return null;
    const alpha = engine.selection_alpha();
    const mask = new SelectionMask(w, h);
    for (let i = 0; i < w * h; i++) {
      const a = alpha[i] ?? 0;
      if (a !== 0) mask.setAlpha(i % w, Math.floor(i / w), a);
    }
    const bbox = mask.bbox();
    if (!bbox) return null;
    return { mask, bbox };
  } catch {
    return undefined;
  } finally {
    if (engine) engine.free();
  }
}

/**
 * Magic Wand: turn the region under (x, y) into a selection mask.
 * `antialias` gives boundary pixels a half-selected edge so feathering and
 * marching ants look right instead of stair-stepping.
 */
export function magicWand(
  px: Uint8ClampedArray,
  w: number,
  h: number,
  x: number,
  y: number,
  opts: RegionOptions & { antialias?: boolean } = {},
): { mask: SelectionMask; bbox: { x: number; y: number; w: number; h: number } } | null {
  const routed = wandWithWasm(px, w, h, x, y, opts);
  if (routed !== undefined) return routed;
  const { map, count, bbox } = regionMap(px, w, h, x, y, opts);
  if (count === 0 || !bbox) return null;
  const mask = new SelectionMask(w, h);
  const antialias = opts.antialias !== false;

  // hard core: load the map tile-wise instead of one setAlpha per pixel
  mask.fillFromMap(map, bbox, 255);
  if (antialias) {
    // one-pixel soft fringe: unmatched neighbours touching a matched pixel
    const x0 = Math.max(0, bbox.x - 1), x1 = Math.min(w - 1, bbox.x + bbox.w);
    const y0 = Math.max(0, bbox.y - 1), y1 = Math.min(h - 1, bbox.y + bbox.h);
    for (let yy = y0; yy <= y1; yy++) {
      for (let xx = x0; xx <= x1; xx++) {
        const i = yy * w + xx;
        if (map[i] === 1) continue;
        const near =
          (xx > 0 && map[i - 1] === 1) ||
          (xx < w - 1 && map[i + 1] === 1) ||
          (yy > 0 && map[i - w] === 1) ||
          (yy < h - 1 && map[i + w] === 1);
        if (near) mask.setAlpha(xx, yy, 128);
      }
    }
  }
  return { mask, bbox };
}

interface WasmFloodEngine {
  flood(x: number, y: number, color: number[], tolerance: number, contiguous: boolean): boolean;
  project_json(name: string): string;
  free(): void;
}

/**
 * Paint Bucket through the Rust engine. Only the plain case is routed: no
 * selection mask and a fully opaque colour, which is what Font Bucket uses by
 * default. Everything else keeps the TypeScript path (ADR-065).
 */
function floodWithWasm(
  grid: TileGrid,
  x: number,
  y: number,
  color: RGBA,
  tolerance: number,
  contiguous: boolean,
): { x: number; y: number; w: number; h: number } | null | undefined {
  const mod = (globalThis as Record<string, unknown>).__guazzoWasmEngineModule as
    | { Engine: { from_project_json(json: string): WasmFloodEngine } }
    | undefined;
  if (!mod) return undefined;
  const w = grid.width, h = grid.height;
  const before = sampleGrid(grid, w, h);
  let engine: WasmFloodEngine | null = null;
  try {
    const doc = new Document(w, h);
    const layer = doc.addLayer("Bucket");
    layer.grid = grid;
    const json = JSON.stringify(serializeProject(doc, "bucket"));
    engine = mod.Engine.from_project_json(json);
    const touched = engine.flood(x, y, [color.r, color.g, color.b, color.a], tolerance, contiguous);
    if (!touched) return null;
    const loaded = deserializeProject(JSON.parse(engine.project_json("bucket"))).doc;
    const out = loaded.allLayers()[0];
    if (!out) return undefined;
    const buf = new Uint8ClampedArray(w * h * 4);
    out.grid.readRect(0, 0, w, h, buf);
    grid.writeRect(0, 0, w, h, buf);
    const after = sampleGrid(grid, w, h);
    let minX = w, minY = h, maxX = -1, maxY = -1;
    for (let yy = 0; yy < h; yy++) {
      for (let xx = 0; xx < w; xx++) {
        const i = (yy * w + xx) * 4;
        for (let k = 0; k < 4; k++) {
          if (before[i + k] !== after[i + k]) {
            if (xx < minX) minX = xx;
            if (yy < minY) minY = yy;
            if (xx > maxX) maxX = xx;
            if (yy > maxY) maxY = yy;
            k = 4;
          }
        }
      }
    }
    return maxX < 0 ? null : { x: minX, y: minY, w: maxX - minX + 1, h: maxY - minY + 1 };
  } catch {
    return undefined;
  } finally {
    if (engine) engine.free();
  }
}

/**
 * Paint Bucket: flood the region under (x, y) on a layer and fill it with
 * `color`, blending source-over so soft selections fade instead of cutting.
 * Returns the affected rect, or null when nothing was painted.
 */
export function floodFill(
  grid: TileGrid,
  x: number,
  y: number,
  color: RGBA,
  opts: RegionOptions & { mask?: PixelMask | null } = {},
): { x: number; y: number; w: number; h: number } | null {
  if (!opts.mask && color.a === 255) {
    const tolerance = Math.max(0, Math.min(255, Math.round(opts.tolerance ?? 32)));
    const routed = floodWithWasm(grid, Math.floor(x), Math.floor(y), color, tolerance, opts.contiguous !== false);
    if (routed !== undefined) return routed;
  }
  const w = grid.width, h = grid.height;
  const px = sampleGrid(grid, w, h);
  const { map, count, bbox } = regionMap(px, w, h, x, y, opts);
  if (count === 0 || !bbox) return null;
  const mask = opts.mask ?? null;

  const out = px.slice();
  const sr = color.r, sg = color.g, sb = color.b;
  for (let yy = 0; yy < h; yy++) {
    for (let xx = 0; xx < w; xx++) {
      const i = yy * w + xx;
      if (map[i] !== 1) continue;
      const ma = mask ? mask.alphaAt(xx, yy) : 255;
      if (ma === 0) continue;
      const as = (color.a / 255) * (ma / 255);
      if (as <= 0) continue;
      const o = i * 4;
      const ad = (out[o + 3] ?? 0) / 255;
      const ao = as + ad * (1 - as);
      const inv = ad * (1 - as);
      out[o] = ((sr * as + (out[o] ?? 0) * inv) / ao) || 0;
      out[o + 1] = ((sg * as + (out[o + 1] ?? 0) * inv) / ao) || 0;
      out[o + 2] = ((sb * as + (out[o + 2] ?? 0) * inv) / ao) || 0;
      out[o + 3] = Math.round(ao * 255);
    }
  }
  grid.writeRect(bbox.x, bbox.y, bbox.w, bbox.h, writeRegion(out, w, bbox));
  return bbox;
}

/** Copy a sub-rect out of a full-canvas RGBA buffer. */
function writeRegion(src: Uint8ClampedArray, srcW: number, r: { x: number; y: number; w: number; h: number }): Uint8ClampedArray {
  const out = new Uint8ClampedArray(r.w * r.h * 4);
  for (let yy = 0; yy < r.h; yy++) {
    const from = ((r.y + yy) * srcW + r.x) * 4;
    out.set(src.subarray(from, from + r.w * 4), yy * r.w * 4);
  }
  return out;
}

interface WasmEraseEngine {
  magic_erase(x: number, y: number, tolerance: number, contiguous: boolean, antialias: boolean): boolean;
  set_selection_alpha(alpha: Uint8Array): void;
  project_json(name: string): string;
  free(): void;
}

/**
 * Magic Eraser through the Rust engine. The browser build preloads the WASM
 * module, so a plain click is routed whenever the selection can be expressed
 * as full-canvas coverage; any error keeps the original TypeScript path.
 * The user's selection is passed as coverage and is never replaced (ADR-136).
 */
function eraseRegionWithWasm(
  grid: TileGrid,
  px: Uint8ClampedArray,
  w: number,
  h: number,
  x: number,
  y: number,
  opts: RegionOptions & { clip?: PixelMask; antialias?: boolean },
): number | undefined {
  const mod = (globalThis as Record<string, unknown>).__guazzoWasmEngineModule as
    | { Engine: { from_project_json(json: string): WasmEraseEngine } }
    | undefined;
  if (!mod) return undefined;
  let engine: WasmEraseEngine | null = null;
  try {
    const doc = new Document(w, h);
    const layer = doc.addLayer("Eraser");
    layer.grid = grid;
    const json = JSON.stringify(serializeProject(doc, "eraser"));
    engine = mod.Engine.from_project_json(json);
    if (opts.clip) {
      const alpha = new Uint8Array(w * h);
      for (let yy = 0; yy < h; yy++) {
        for (let xx = 0; xx < w; xx++) {
          alpha[yy * w + xx] = opts.clip!.alphaAt(xx, yy);
        }
      }
      engine.set_selection_alpha(alpha);
    }
    const tolerance = Math.max(0, Math.min(255, Math.round(opts.tolerance ?? 32)));
    const touched = engine.magic_erase(
      Math.floor(x), Math.floor(y), tolerance,
      opts.contiguous !== false, opts.antialias !== false,
    );
    if (!touched) return 0;
    const loaded = deserializeProject(JSON.parse(engine.project_json("eraser"))).doc;
    const out = loaded.allLayers()[0];
    if (!out) return undefined;
    const buf = new Uint8ClampedArray(w * h * 4);
    out.grid.readRect(0, 0, w, h, buf);
    grid.writeRect(0, 0, w, h, buf);
    const after = sampleGrid(grid, w, h);
    let erased = 0;
    for (let i = 3; i < after.length; i += 4) {
      if ((px[i] ?? 0) > (after[i] ?? 0)) erased++;
    }
    return erased;
  } catch {
    return undefined;
  } finally {
    if (engine) engine.free();
  }
}

/**
 * Magic Eraser: the wand's region, clipped to the current selection and then
 * cleared. Returns the pixel count erased, or 0 when the seed found nothing.
 *
 * The clip is applied to the mask rather than by intersecting selections so a
 * Magic Eraser never replaces the user's selection — it obeys it and leaves it
 * exactly as it was.
 */
export function eraseRegion(
  grid: TileGrid,
  px: Uint8ClampedArray,
  w: number,
  h: number,
  x: number,
  y: number,
  opts: RegionOptions & { clip?: PixelMask; antialias?: boolean } = {},
): number {
  const routed = eraseRegionWithWasm(grid, px, w, h, x, y, opts);
  if (routed !== undefined) return routed;
  const hit = magicWand(px, w, h, x, y, opts);
  if (!hit) return 0;
  const mask = hit.mask;
  const clip = opts.clip;
  let erased = 0;
  if (clip) {
    mask.forEachTile((t, _tx, _ty, bx, by) => {
      for (let yy = 0; yy < TILE; yy++) {
        for (let xx = 0; xx < TILE; xx++) {
          const i = yy * TILE + xx;
          const a = t[i] ?? 0;
          if (a === 0) continue;
          const docX = bx + xx, docY = by + yy;
          if (docX >= w || docY >= h) continue;
          const c = clip.alphaAt(docX, docY);
          // Outside the selection the region must survive: narrow the mask
          // (drop the pixel) rather than the paint (which would keep it).
          if (c === 0) { t[i] = 0; continue; }
          const next = Math.round((a * c) / 255);
          t[i] = next;
          if (next > 0) erased++;
        }
      }
    });
    if (erased === 0) return 0;
  } else {
    mask.forEachTile((t) => {
      for (let i = 0; i < t.length; i++) if ((t[i] ?? 0) > 0) erased++;
    });
  }
  clearMasked(grid, mask);
  return erased;
}
