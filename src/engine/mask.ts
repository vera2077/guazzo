/**
 * SelectionMask — a sparse 1-byte-per-pixel selection alpha (0 or 255).
 *
 * Photoshop-style selections are masks, not rects: the marquee is a special
 * case, the lasso is a freehand polygon, and every paint/adjust/filter
 * operation must clip per-pixel. Mask storage mirrors TileGrid: sparse tiles
 * of TILE×TILE bytes, allocated on demand.
 */

import { TILE, type TileGrid } from "./tile.ts";

interface WasmRectEngine {
  set_selection_alpha(alpha: Uint8Array): void;
  invert_selection(): void;
  select_rect(x: number, y: number, width: number, height: number): void;
  select_ellipse(x: number, y: number, width: number, height: number): void;
  select_polygon(points: number[], winding: string): boolean;
  selection_dab(x: number, y: number, radius: number, target: number): void;
  selection_alpha(): Uint8Array;
  free(): void;
}

/**
 * Rectangular selection through the Rust engine. The browser build preloads
 * the WASM module; only fresh masks are routed so additive/subtractive drags
 * keep merging through the original TypeScript path (ADR-075).
 */
/** Paint a hard circular Quick Mask dab through WASM; false means fall back locally. */
export function quickMaskDabWithWasm(mask: SelectionMask, x: number, y: number, radius: number, target: number): boolean {
  const mod = (globalThis as Record<string, unknown>).__guazzoWasmEngineModule as { Engine: new (width: number, height: number) => WasmRectEngine } | undefined;
  if (!mod) return false;
  let engine: WasmRectEngine | undefined;
  try {
    engine = new mod.Engine(mask.width, mask.height);
    const alpha = new Uint8Array(mask.width * mask.height);
    for (let i = 0; i < alpha.length; i++) alpha[i] = mask.alphaAt(i % mask.width, Math.floor(i / mask.width));
    engine.set_selection_alpha(alpha);
    engine.selection_dab(x, y, radius, target);
    const next = engine.selection_alpha();
    if (next.length !== alpha.length) return false;
    for (let i = 0; i < next.length; i++) mask.setAlpha(i % mask.width, Math.floor(i / mask.width), next[i]!);
    return true;
  } catch {
    return false;
  } finally {
    if (engine) engine.free();
  }
}
function selectRectWithWasm(mask: SelectionMask, x: number, y: number, w: number, h: number): boolean {
  const mod = (globalThis as Record<string, unknown>).__guazzoWasmEngineModule as
    | { Engine: new (width: number, height: number) => WasmRectEngine }
    | undefined;
  if (!mod) return false;
  let engine: WasmRectEngine | null = null;
  try {
    engine = new mod.Engine(mask.width, mask.height);
    engine.select_rect(x, y, w, h);
    const alpha = engine.selection_alpha();
    if (alpha.length !== mask.width * mask.height) return false;
    for (let i = 0; i < alpha.length; i++) {
      const a = alpha[i] ?? 0;
      if (a !== 0) mask.setAlpha(i % mask.width, Math.floor(i / mask.width), a);
    }
    return true;
  } catch {
    return false;
  } finally {
    if (engine) engine.free();
  }
}

/**
 * Elliptical selection through the Rust engine. Fresh masks only: additive or
 * subtractive drags keep merging through the original TypeScript path.
 */
function selectEllipseWithWasm(mask: SelectionMask, x: number, y: number, w: number, h: number): boolean {
  const mod = (globalThis as Record<string, unknown>).__guazzoWasmEngineModule as
    | { Engine: new (width: number, height: number) => WasmRectEngine }
    | undefined;
  if (!mod) return false;
  let engine: WasmRectEngine | null = null;
  try {
    engine = new mod.Engine(mask.width, mask.height);
    engine.select_ellipse(x, y, w, h);
    const alpha = engine.selection_alpha();
    if (alpha.length !== mask.width * mask.height) return false;
    for (let i = 0; i < alpha.length; i++) {
      const a = alpha[i] ?? 0;
      if (a !== 0) mask.setAlpha(i % mask.width, Math.floor(i / mask.width), a);
    }
    return true;
  } catch {
    return false;
  } finally {
    if (engine) engine.free();
  }
}

/**
 * Polygonal / freehand-lasso selection through the Rust engine. Fresh masks
 * only: additive or subtractive drags keep merging in TypeScript.
 */
function selectPolygonWithWasm(
  mask: SelectionMask,
  points: readonly (readonly [number, number])[],
  winding: "evenodd" | "nonzero",
): boolean {
  const mod = (globalThis as Record<string, unknown>).__guazzoWasmEngineModule as
    | { Engine: new (width: number, height: number) => WasmRectEngine }
    | undefined;
  if (!mod) return false;
  let engine: WasmRectEngine | null = null;
  try {
    engine = new mod.Engine(mask.width, mask.height);
    const flat: number[] = [];
    for (const [x, y] of points) { flat.push(x, y); }
    if (!engine.select_polygon(flat, winding)) return false;
    const alpha = engine.selection_alpha();
    if (alpha.length !== mask.width * mask.height) return false;
    for (let i = 0; i < alpha.length; i++) {
      const a = alpha[i] ?? 0;
      if (a !== 0) mask.setAlpha(i % mask.width, Math.floor(i / mask.width), a);
    }
    return true;
  } catch {
    return false;
  } finally {
    if (engine) engine.free();
  }
}

/**
 * Invert selection coverage through the Rust engine. The browser build preloads
 * the module; any error leaves the original TypeScript inversion in place (ADR-098).
 */
function invertWithWasm(mask: SelectionMask): boolean {
  const mod = (globalThis as Record<string, unknown>).__guazzoWasmEngineModule as
    | { Engine: new (width: number, height: number) => WasmRectEngine }
    | undefined;
  if (!mod) return false;
  let engine: WasmRectEngine | null = null;
  try {
    engine = new mod.Engine(mask.width, mask.height);
    const alpha = new Uint8Array(mask.width * mask.height);
    for (let y = 0; y < mask.height; y++) {
      for (let x = 0; x < mask.width; x++) alpha[y * mask.width + x] = mask.alphaAt(x, y);
    }
    engine.set_selection_alpha(alpha);
    engine.invert_selection();
    const outAlpha = engine.selection_alpha();
    if (outAlpha.length !== alpha.length) return false;
    for (let y = 0; y < mask.height; y++) {
      for (let x = 0; x < mask.width; x++) mask.setAlpha(x, y, outAlpha[y * mask.width + x] ?? 0);
    }
    return true;
  } catch {
    return false;
  } finally {
    if (engine) engine.free();
  }
}
import { Document } from "./document.ts";
import { serializeProject, deserializeProject } from "./io.ts";

/** Minimal per-pixel clip contract used by paint/adjust/filter/gradient. */
export interface PixelMask {
  /** Selection alpha at document coordinates; 0 = not selected. */
  alphaAt(x: number, y: number): number;
}

export class SelectionMask implements PixelMask {
  readonly width: number;
  readonly height: number;
  private tiles: (Uint8Array | undefined)[];
  /** bumped on every edit, so derived geometry (the outline) can be cached */
  private rev = 0;
  private outlineCache: {
    rev: number;
    value: { h: Array<[number, number, number]>; v: Array<[number, number, number]> };
  } | null = null;

  constructor(width: number, height: number) {
    this.width = width;
    this.height = height;
    this.tiles = new Array(Math.ceil(width / TILE) * Math.ceil(height / TILE));
  }

  private tileIndex(tx: number, ty: number): number {
    return ty * Math.ceil(this.width / TILE) + tx;
  }

  alphaAt(x: number, y: number): number {
    if (x < 0 || y < 0 || x >= this.width || y >= this.height) return 0;
    const tx = Math.floor(x / TILE), ty = Math.floor(y / TILE);
    const t = this.tiles[this.tileIndex(tx, ty)];
    if (!t) return 0;
    return t[(y - ty * TILE) * TILE + (x - tx * TILE)] ?? 0;
  }

  /** Public per-pixel writer: 0 clears, 255 selects, anything between feathers. */
  setAlpha(x: number, y: number, alpha: number): void {
    const v = Math.max(0, Math.min(255, Math.round(alpha)));
    if (x < 0 || y < 0 || x >= this.width || y >= this.height) return;
    const tx = Math.floor(x / TILE), ty = Math.floor(y / TILE);
    const i = this.tileIndex(tx, ty);
    let t = this.tiles[i];
    if (!t) {
      if (v === 0) return; // nothing to clear in an unallocated tile
      t = new Uint8Array(TILE * TILE);
      this.tiles[i] = t;
    }
    const off = (y - ty * TILE) * TILE + (x - tx * TILE);
    if (t[off] === v) return; // no change, keep the outline cache valid
    t[off] = v;
    this.rev++;
  }

  /**
   * AI6: deep copy for the undo stack. A selection is document state the user
   * edits, so Ctrl+Z has to bring it back — and a copy is what makes that safe:
   * the live mask keeps being mutated by the next Refine or Select and Mask.
   * Only allocated tiles are copied, so an empty or rectangular selection costs
   * its edge, not the canvas (a 16384² mask of bytes would be 268 MB).
   */
  clone(): SelectionMask {
    const copy = new SelectionMask(this.width, this.height);
    for (let i = 0; i < this.tiles.length; i++) {
      const t = this.tiles[i];
      if (!t) continue;
      copy.tiles[i] = t.slice();
    }
    return copy;
  }

  /** Bytes this mask actually holds — for the history budget, not for display. */
  allocatedBytes(): number {
    let n = 0;
    for (const t of this.tiles) if (t) n += t.byteLength;
    return n;
  }

  /** Border as merged horizontal/vertical runs, for marching ants. */
  outline(): { h: Array<[number, number, number]>; v: Array<[number, number, number]> } {
    if (this.outlineCache && this.outlineCache.rev === this.rev) return this.outlineCache.value;
    const result = this.computeOutline();
    this.outlineCache = { rev: this.rev, value: result };
    return result;
  }

  private computeOutline(): { h: Array<[number, number, number]>; v: Array<[number, number, number]> } {
    const b = this.bbox();
    const h: Array<[number, number, number]> = [];
    const v: Array<[number, number, number]> = [];
    if (!b) return { h, v };
    const x1 = b.x + b.w, y1 = b.y + b.h;
    const on = (x: number, y: number): boolean => this.alphaAt(x, y) >= 128;
    // horizontal edges: rows where coverage differs from the row above
    for (let y = b.y; y <= y1; y++) {
      let run = -1;
      for (let x = b.x; x <= x1; x++) {
        const edge = x < x1 && on(x, y) !== on(x, y - 1);
        if (edge && run < 0) run = x;
        else if (!edge && run >= 0) { h.push([run, x, y]); run = -1; }
      }
    }
    // vertical edges: columns where coverage differs from the column to the left
    for (let x = b.x; x <= x1; x++) {
      let run = -1;
      for (let y = b.y; y <= y1; y++) {
        const edge = y < y1 && on(x, y) !== on(x - 1, y);
        if (edge && run < 0) run = y;
        else if (!edge && run >= 0) { v.push([run, y, x]); run = -1; }
      }
    }
    return { h, v };
  }

  private setPx(x: number, y: number, on: boolean): void {
    this.setAlpha(x, y, on ? 255 : 0);
  }

  clear(): void {
    this.rev++;
    this.tiles = new Array(this.tiles.length);
  }

  /** Iterate allocated mask tiles row-major; bx/by = tile origin in doc coords. */
  forEachTile(cb: (t: Uint8Array, tx: number, ty: number, bx: number, by: number) => void): void {
    const cols = Math.ceil(this.width / TILE);
    for (let i = 0; i < this.tiles.length; i++) {
      const t = this.tiles[i];
      if (!t) continue;
      cb(t, i % cols, Math.floor(i / cols), (i % cols) * TILE, Math.floor(i / cols) * TILE);
    }
  }

  isEmpty(): boolean {
    for (const t of this.tiles) if (t) return false;
    return true;
  }

  /** Bounding box of selected pixels, or null when empty. */
  bbox(): { x: number; y: number; w: number; h: number } | null {
    let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity;
    this.forEachTile((t, _tx, _ty, bx, by) => {
      for (let yy = 0; yy < TILE; yy++) {
        for (let xx = 0; xx < TILE; xx++) {
          if ((t[yy * TILE + xx] ?? 0) !== 0) {
            const gx = bx + xx, gy = by + yy;
            if (gx < minX) minX = gx;
            if (gy < minY) minY = gy;
            if (gx > maxX) maxX = gx;
            if (gy > maxY) maxY = gy;
          }
        }
      }
    });
    if (minX === Infinity) return null;
    return { x: minX, y: minY, w: maxX - minX + 1, h: maxY - minY + 1 };
  }

  /**
   * Bulk-load a full-width region map (1 = selected) without a setAlpha call
   * per pixel. Quick Selection builds exactly this map; the per-pixel writer
   * spends more time on tile division than on the flood.
   */
  fillFromMap(map: Uint8Array, bbox: { x: number; y: number; w: number; h: number }, alpha = 255): void {
    if (alpha === 0) return;
    const v = Math.max(0, Math.min(255, Math.round(alpha)));
    const x1 = Math.max(0, bbox.x), y1 = Math.max(0, bbox.y);
    const x2 = Math.min(this.width, bbox.x + bbox.w), y2 = Math.min(this.height, bbox.y + bbox.h);
    if (x1 >= x2 || y1 >= y2) return;
    let changed = false;
    for (let ty = Math.floor(y1 / TILE); ty <= Math.floor((y2 - 1) / TILE); ty++) {
      for (let tx = Math.floor(x1 / TILE); tx <= Math.floor((x2 - 1) / TILE); tx++) {
        const bx = tx * TILE, by = ty * TILE;
        const tileIndex = this.tileIndex(tx, ty);
        let t = this.tiles[tileIndex];
        const sx = Math.max(x1, bx), ex = Math.min(x2, bx + TILE);
        const sy = Math.max(y1, by), ey = Math.min(y2, by + TILE);
        for (let y = sy; y < ey; y++) {
          const row = y * this.width;
          const off = (y - by) * TILE;
          for (let x = sx; x < ex; x++) {
            if (map[row + x] === 0) continue;
            if (!t) { t = new Uint8Array(TILE * TILE); this.tiles[tileIndex] = t; }
            const o = off + (x - bx);
            if (t[o] !== v) { t[o] = v; changed = true; }
          }
        }
      }
    }
    if (changed) this.rev++;
  }

  selectRect(x: number, y: number, w: number, h: number): void {
    if (this.isEmpty() && selectRectWithWasm(this, x, y, w, h)) return;
    const x1 = Math.max(0, Math.floor(x)), y1 = Math.max(0, Math.floor(y));
    const x2 = Math.min(this.width, Math.ceil(x + w)), y2 = Math.min(this.height, Math.ceil(y + h));
    for (let gy = y1; gy < y2; gy++) for (let gx = x1; gx < x2; gx++) this.setPx(gx, gy, true);
  }

  selectEllipse(x: number, y: number, w: number, h: number): void {
    if (w <= 0 || h <= 0) return;
    if (this.isEmpty() && selectEllipseWithWasm(this, x, y, w, h)) return;
    const cx = x + w / 2, cy = y + h / 2;
    const rx = w / 2, ry = h / 2;
    const x1 = Math.max(0, Math.floor(x)), y1 = Math.max(0, Math.floor(y));
    const x2 = Math.min(this.width, Math.ceil(x + w)), y2 = Math.min(this.height, Math.ceil(y + h));
    for (let gy = y1; gy < y2; gy++) {
      for (let gx = x1; gx < x2; gx++) {
        const dx = (gx + 0.5 - cx) / rx, dy = (gy + 0.5 - cy) / ry;
        if (dx * dx + dy * dy <= 1) this.setPx(gx, gy, true);
      }
    }
  }

  /** Even-odd point-in-polygon rasterization at pixel centers. */
  /**
   * Rasterise a closed path into the selection.
   *
   * AI3: the old version was binary at pixel centres, which made every lasso and
   * pen edge hard-edged — the path code claimed antialiasing and did not deliver
   * it. Coverage is now 4×4 supersampled, so a diagonal edge gets real partial
   * alphas like the marquee already does. `winding: "nonzero"` (the pen's default)
   * also fills a self-crossing path the way a path outline looks, while
   * `"evenodd"` keeps the old lasso behaviour for overlapping loops.
   */
  selectPolygon(
    points: readonly (readonly [number, number])[],
    winding: "evenodd" | "nonzero" = "evenodd",
  ): boolean {
    if (points.length < 3) return false;
    if (this.isEmpty() && selectPolygonWithWasm(this, points, winding)) return true;
    let minX = Infinity, minY = Infinity, maxX = -Infinity, maxY = -Infinity;
    for (const [px, py] of points) {
      if (px < minX) minX = px;
      if (py < minY) minY = py;
      if (px > maxX) maxX = px;
      if (py > maxY) maxY = py;
    }
    const x1 = Math.max(0, Math.floor(minX)), y1 = Math.max(0, Math.floor(minY));
    const x2 = Math.min(this.width, Math.ceil(maxX)), y2 = Math.min(this.height, Math.ceil(maxY));
    if (x2 <= x1 || y2 <= y1) return false;
    const SS = 4;
    const S = SS * SS;
    let any = false;
    for (let gy = y1; gy < y2; gy++) {
      for (let gx = x1; gx < x2; gx++) {
        let hits = 0;
        for (let sy = 0; sy < SS; sy++) {
          const py = gy + (sy + 0.5) / SS;
          for (let sx = 0; sx < SS; sx++) {
            const px = gx + (sx + 0.5) / SS;
            let inside = false;
            let wind = 0;
            for (let i = 0, j = points.length - 1; i < points.length; j = i++) {
              const yi = points[i]![1]!, yj = points[j]![1]!;
              const xi = points[i]![0]!, xj = points[j]![0]!;
              // crossing test against a rightward horizontal ray
              if ((yi > py) !== (yj > py) && px < ((xj - xi) * (py - yi)) / (yj - yi) + xi) {
                inside = !inside;
                wind += yi < yj ? 1 : -1;
              }
            }
            if (winding === "nonzero" ? wind !== 0 : inside) hits++;
          }
        }
        if (hits > 0) {
          this.setAlpha(gx, gy, Math.round((hits / S) * 255));
          any = true;
        }
      }
    }
    return any;
  }

  /** Flip selection inside the document bounds (allocates every tile). */
  invert(): void {
    this.rev++;
    if (invertWithWasm(this)) return;
    const cols = Math.ceil(this.width / TILE), rows = Math.ceil(this.height / TILE);
    for (let ty = 0; ty < rows; ty++) {
      for (let tx = 0; tx < cols; tx++) {
        const i = this.tileIndex(tx, ty);
        let t = this.tiles[i];
        if (!t) {
          t = new Uint8Array(TILE * TILE);
          this.tiles[i] = t;
        }
        // AP1: invert the COVERAGE, not a binary. A hard 0/255 flip turned every
        // partially covered edge pixel (the antialiasing AI3 added) into fully
        // selected or fully hidden, so Ctrl+Shift+I grew a 1-px ring along the
        // old edge and discarded the coverage.
        for (let k = 0; k < t.length; k++) t[k] = 255 - (t[k] ?? 0);
      }
    }
  }

  /** True when every selected pixel is inside the given rect (fast paths). */
  isRect(): { x: number; y: number; w: number; h: number } | null {
    const b = this.bbox();
    if (!b) return null;
    // sample the bbox border: a rect selection has no selected pixels strictly
    // inside its own border ring, an ellipse/lasso does
    let solidRing = true;
    for (let gx = b.x; gx < b.x + b.w && solidRing; gx++) {
      if (this.alphaAt(gx, b.y) === 0 || this.alphaAt(gx, b.y + b.h - 1) === 0) solidRing = false;
    }
    for (let gy = b.y; gy < b.y + b.h && solidRing; gy++) {
      if (this.alphaAt(b.x, gy) === 0 || this.alphaAt(b.x + b.w - 1, gy) === 0) solidRing = false;
    }
    return solidRing ? b : null;
  }
}

/**
 * A hard rectangular selection can be erased by the Rust engine; feathered or
 * non-rectangular selections stay on the TypeScript path.
 */
function solidRectOf(mask: SelectionMask): { x: number; y: number; w: number; h: number } | null {
  let minX = Infinity, minY = Infinity, maxX = -1, maxY = -1, count = 0, binary = true;
  mask.forEachTile((mt, _tx, _ty, bx, by) => {
    for (let yy = 0; yy < TILE; yy++) {
      for (let xx = 0; xx < TILE; xx++) {
        const a = mt[yy * TILE + xx] ?? 0;
        if (a === 0) continue;
        if (a !== 255) { binary = false; continue; }
        const gx = bx + xx, gy = by + yy;
        if (gx >= mask.width || gy >= mask.height) continue;
        count++;
        if (gx < minX) minX = gx;
        if (gy < minY) minY = gy;
        if (gx > maxX) maxX = gx;
        if (gy > maxY) maxY = gy;
      }
    }
  });
  if (!binary || count === 0) return null;
  if (count !== (maxX - minX + 1) * (maxY - minY + 1)) return null;
  return { x: minX, y: minY, w: maxX - minX + 1, h: maxY - minY + 1 };
}

interface WasmClearEngine {
  select_rect(x: number, y: number, w: number, h: number): void;
  clear_selection(): boolean;
  project_json(name: string): string;
  free(): void;
}

function clearMaskedWithWasm(grid: TileGrid, r: { x: number; y: number; w: number; h: number }): boolean {
  const mod = (globalThis as Record<string, unknown>).__guazzoWasmEngineModule as
    | { Engine: { from_project_json(json: string): WasmClearEngine } }
    | undefined;
  if (!mod) return false;
  let engine: WasmClearEngine | null = null;
  try {
    const doc = new Document(grid.width, grid.height);
    const layer = doc.addLayer("Erase");
    layer.grid = grid;
    const json = JSON.stringify(serializeProject(doc, "clear"));
    engine = mod.Engine.from_project_json(json);
    engine.select_rect(r.x, r.y, r.w, r.h);
    engine.clear_selection();
    const loaded = deserializeProject(JSON.parse(engine.project_json("clear"))).doc;
    const out = loaded.allLayers()[0];
    if (!out) return false;
    const buf = new Uint8ClampedArray(grid.width * grid.height * 4);
    out.grid.readRect(0, 0, grid.width, grid.height, buf);
    grid.writeRect(0, 0, grid.width, grid.height, buf);
    return true;
  } catch {
    return false;
  } finally {
    if (engine) engine.free();
  }
}

/** Erase layer pixels under a selection mask (the Delete key).
 *  Alpha scales by (1 - ma/255); rgb is kept (straight-alpha semantics). */
export function clearMasked(grid: TileGrid, mask: SelectionMask): void {
  const rect = solidRectOf(mask);
  if (rect && clearMaskedWithWasm(grid, rect)) return;
  mask.forEachTile((mt, tx, ty, bx, by) => {
    const tile = grid.tile(tx, ty, false);
    if (!tile) return; // nothing painted in this region
    const d = tile.data;
    let touched = false;
    for (let yy = 0; yy < TILE; yy++) {
      for (let xx = 0; xx < TILE; xx++) {
        const ma = mt[yy * TILE + xx] ?? 0;
        if (ma === 0) continue;
        const docX = bx + xx, docY = by + yy;
        if (docX >= grid.width || docY >= grid.height) continue;
        const p = (yy * TILE + xx) * 4;
        const a = d[p + 3] ?? 0;
        if (a === 0) continue;
        d[p + 3] = a * (1 - ma / 255);
        touched = true;
      }
    }
    if (touched) tile.version++;
  });
}
