// Optional bridge to the experimental Rust/WASM engine.
//
// The native shell is the shipping app; this adapter exists so the browser UI
// can exercise the Rust compositor behind the same document state. It is
// opt-in (the kill switch defaults to "original") and every failure falls back
// to the TypeScript path, so a missing `pkg/` or a single-file `file://` build
// can never break export.

interface WasmEngine {
  composite_into(out: Uint8Array): number;
  flatten(): void;
  merge_down(): number;
  duplicate_layer(id: number): number;
  add_layer_above(refId: number, name: string): number;
  delete_layer(id: number): number;
  rename_layer(id: number, name: string, label: string): void;
  set_layer_visible(id: number, visible: boolean): void;
  set_layer_locked(id: number, locked: boolean): void;
  set_layer_blend(id: number, mode: string, label: string): void;
  new_group_above(refId: number, name: string): number;
  group_layer(id: number, name: string): number;
  ungroup(id: number): number;
  move_layer_relative(delta: number): number;
  layer_index(id: number): number;
  rotate(quarterTurns: number): void;
  flip(horizontal: boolean): void;
  trim(tolerance: number): boolean;
  resize(width: number, height: number): void;
  resize_canvas(width: number, height: number, ax: number, ay: number): void;
  perspective(quad: number[], outW: number, outH: number): void;
  set_layer_effects(id: number, effects_json: string, label: string): void;
  set_active_layer(id: number): boolean;
  project_json(name: string): string;
  free(): void;
}

interface WasmModule {
  default(): Promise<unknown>;
  Engine: { from_project_json(json: string): WasmEngine };
}

export type EngineChoice = "original" | "wasm";

const MODULE_URL = "/rust/guazzo-wasm/pkg-web/guazzo_wasm.js";

/** Read the kill switch fresh so a console/localStorage flip takes effect at once. */
export function engineChoice(): EngineChoice {
  try {
    const q = new URLSearchParams(location.search).get("engine");
    if (q === "wasm" || q === "original") return q;
    return localStorage.getItem("guazzo-engine") === "wasm" ? "wasm" : "original";
  } catch {
    return "original";
  }
}

export function wasmEnabled(): boolean {
  return engineChoice() === "wasm";
}

let modulePromise: Promise<WasmModule> | null = null;

function loadModule(): Promise<WasmModule> {
  modulePromise ??= import(/* @vite-ignore */ MODULE_URL) as Promise<WasmModule>;
  return modulePromise;
}
/**
 * Warm the module for the synchronous paint route. The browser brush calls
 * `stampDab` synchronously, so the module must already be initialized and
 * cached before the first stroke. Any failure is silent: `stampDab` simply
 * keeps using the original TypeScript path.
 */
export async function preloadWasmEngine(): Promise<void> {
  const mod = await loadModule();
  await mod.default();
  (globalThis as Record<string, unknown>).__guazzoWasmEngineModule = mod;
}

if (wasmEnabled()) void preloadWasmEngine().catch(() => {});

/**
 * Composite a serialized project through the Rust engine.
 * Throws on any wasm failure; callers choose whether to fall back.
 */
export async function compositeWithWasm(json: string, width: number, height: number): Promise<ImageData> {
  const mod = await loadModule();
  await mod.default();
  const engine = mod.Engine.from_project_json(json);
  try {
    const data = new Uint8Array(width * height * 4);
    const written = engine.composite_into(data);
    if (written !== data.length) {
      throw new Error(`Rust engine wrote ${written} of ${data.length} bytes`);
    }
    return new ImageData(new Uint8ClampedArray(data.buffer), width, height);
  } finally {
    engine.free();
  }
}

/**
 * Flatten a serialized project through the Rust engine and return the new
 * project JSON. Throws on any wasm failure; the caller falls back to the
 * original flatten path and keeps the user's document untouched.
 */
export async function flattenWithWasm(json: string, name: string): Promise<string> {
  const mod = await loadModule();
  await mod.default();
  const engine = mod.Engine.from_project_json(json);
  try {
    engine.flatten();
    return engine.project_json(name);
  } finally {
    engine.free();
  }
}

/**
 * Merge the active layer down through the Rust engine and return the new
 * project JSON. Import failures and merge refusals throw; the caller keeps the
 * user's document and falls back to the original command.
 */
export async function mergeDownWithWasm(json: string, name: string, activeId: number): Promise<string> {
  const mod = await loadModule();
  await mod.default();
  const engine = mod.Engine.from_project_json(json);
  try {
    // The project does not serialize which layer is active. Restore it before
    // merging, or a middle layer merges the wrong pair.
    if (!engine.set_active_layer(activeId)) throw new Error("Merge Down: the active layer is not in this project");
    engine.merge_down();
    return engine.project_json(name);
  } finally {
    engine.free();
  }
}

// Names used by the dynamic adapter contract in main.ts. Keep the older
// descriptive exports above for callers that still import them directly.
export const wasmReady = wasmEnabled;
export const wasmComposite = compositeWithWasm;
export const wasmFlatten = flattenWithWasm;
export const wasmMergeDown = mergeDownWithWasm;

/** Delete a layer (subtree included) through Rust. */
export async function deleteLayerWithWasm(
  json: string,
  name: string,
  activeId: number,
): Promise<{ json: string; index: number; active: number }> {
  const mod = await loadModule();
  await mod.default();
  const engine = mod.Engine.from_project_json(json);
  try {
    if (!engine.set_active_layer(activeId)) throw new Error("Delete Layer: the layer is not in this project");
    const active = engine.delete_layer(activeId);
    return { json: engine.project_json(name), index: engine.layer_index(active), active };
  } finally {
    engine.free();
  }
}

async function groupEdit(
  json: string, name: string, activeId: number,
  run: (engine: WasmEngine) => number,
): Promise<{ json: string; index: number }> {
  const mod = await loadModule();
  await mod.default();
  const engine = mod.Engine.from_project_json(json);
  try {
    if (!engine.set_active_layer(activeId)) throw new Error("Group edit: the active layer is not in this project");
    const active = run(engine);
    return { json: engine.project_json(name), index: engine.layer_index(active) };
  } finally {
    engine.free();
  }
}

/** New Group above the active layer through Rust. */
export function newGroupWithWasm(json: string, name: string, activeId: number, groupName: string) {
  return groupEdit(json, name, activeId, (engine) => engine.new_group_above(activeId, groupName));
}

/** Wrap the active layer in a group through Rust. */
export function groupLayerWithWasm(json: string, name: string, activeId: number, groupName: string) {
  return groupEdit(json, name, activeId, (engine) => engine.group_layer(activeId, groupName));
}

/** Ungroup the active group through Rust. */
export function ungroupWithWasm(json: string, name: string, activeId: number) {
  return groupEdit(json, name, activeId, (engine) => engine.ungroup(activeId));
}

/** Move the active layer up/down through Rust. */
export async function moveLayerWithWasm(json: string, name: string, activeId: number, delta: number) {
  const mod = await loadModule();
  await mod.default();
  const engine = mod.Engine.from_project_json(json);
  try {
    if (!engine.set_active_layer(activeId)) throw new Error("Move Layer: the active layer is not in this project");
    const active = engine.move_layer_relative(delta);
    return { json: engine.project_json(name), index: engine.layer_index(active), active };
  } finally {
    engine.free();
  }
}

/** Rename a layer through Rust, returning the saved project. */
export async function renameLayerWithWasm(
  json: string, name: string, id: number, newName: string, label: string,
): Promise<string> {
  const mod = await loadModule();
  await mod.default();
  const engine = mod.Engine.from_project_json(json);
  try {
    engine.rename_layer(id, newName, label);
    return engine.project_json(name);
  } finally {
    engine.free();
  }
}
/** Show or hide a layer through Rust, returning the saved project. */
export async function setLayerVisibleWithWasm(
  json: string, name: string, id: number, visible: boolean,
): Promise<string> {
  const mod = await loadModule();
  await mod.default();
  const engine = mod.Engine.from_project_json(json);
  try {
    engine.set_layer_visible(id, visible);
    return engine.project_json(name);
  } finally {
    engine.free();
  }
}

/** Lock or unlock a layer through Rust, returning the saved project. */
export async function setLayerLockedWithWasm(
  json: string, name: string, id: number, locked: boolean,
): Promise<string> {
  const mod = await loadModule();
  await mod.default();
  const engine = mod.Engine.from_project_json(json);
  try {
    engine.set_layer_locked(id, locked);
    return engine.project_json(name);
  } finally {
    engine.free();
  }
}

/** Change a layer's blend mode through Rust, returning the project and flat index. */
export async function setLayerBlendWithWasm(
  json: string, name: string, id: number, mode: string, label: string,
): Promise<{ json: string; index: number }> {
  const mod = await loadModule();
  await mod.default();
  const engine = mod.Engine.from_project_json(json);
  try {
    const index = engine.layer_index(id);
    if (index < 0) throw new Error("Blend: the layer is not in this project");
    engine.set_active_layer(id);
    engine.set_layer_blend(id, mode, label);
    return { json: engine.project_json(name), index };
  } finally {
    engine.free();
  }
}

/** Set layer effects through Rust, returning the saved project. */
export async function setLayerEffectsWithWasm(
  json: string, name: string, id: number, effects: unknown, label: string,
): Promise<string> {
  const mod = await loadModule();
  await mod.default();
  const engine = mod.Engine.from_project_json(json);
  try {
    if (engine.layer_index(id) < 0) throw new Error("Layer Style: the layer is not in this project");
    if (!engine.set_active_layer(id)) throw new Error("Layer Style: could not activate the layer");
    engine.set_layer_effects(id, JSON.stringify(effects), label);
    return engine.project_json(name);
  } finally {
    engine.free();
  }
}

/** Add a pixel layer above the active layer through Rust. */
export async function addLayerWithWasm(
  json: string,
  name: string,
  activeId: number,
  layerName: string,
): Promise<{ json: string; index: number }> {
  const mod = await loadModule();
  await mod.default();
  const engine = mod.Engine.from_project_json(json);
  try {
    if (!engine.set_active_layer(activeId)) throw new Error("Add Layer: the active layer is not in this project");
    const active = engine.add_layer_above(activeId, layerName);
    return { json: engine.project_json(name), index: engine.layer_index(active) };
  } finally {
    engine.free();
  }
}

/**
 * Duplicate the active layer (subtree included) above its source through Rust.
 * The active id is restored explicitly because project JSON does not carry it.
 */
export async function duplicateLayerWithWasm(
  json: string,
  name: string,
  activeId: number,
): Promise<{ json: string; active: number; index: number }> {
  const mod = await loadModule();
  await mod.default();
  const engine = mod.Engine.from_project_json(json);
  try {
    if (!engine.set_active_layer(activeId)) throw new Error("Duplicate Layer: the active layer is not in this project");
    const active = engine.duplicate_layer(activeId);
    return { json: engine.project_json(name), active, index: engine.layer_index(active) };
  } finally {
    engine.free();
  }
}

export async function resizeWithWasm(json: string, name: string, width: number, height: number): Promise<string> {
  const mod = await loadModule();
  await mod.default();
  const engine = mod.Engine.from_project_json(json);
  try {
    engine.resize(width, height);
    return engine.project_json(name);
  } finally {
    engine.free();
  }
}

export async function resizeCanvasWithWasm(json: string, name: string, width: number, height: number, ax: number, ay: number): Promise<string> {
  const mod = await loadModule();
  await mod.default();
  const engine = mod.Engine.from_project_json(json);
  try {
    engine.resize_canvas(width, height, ax, ay);
    return engine.project_json(name);
  } finally {
    engine.free();
  }
}

export async function rotateWithWasm(json: string, name: string, quarterTurns: number): Promise<string> {
  const mod = await loadModule();
  await mod.default();
  const engine = mod.Engine.from_project_json(json);
  try {
    engine.rotate(quarterTurns);
    return engine.project_json(name);
  } finally {
    engine.free();
  }
}

export async function flipWithWasm(json: string, name: string, horizontal: boolean): Promise<string> {
  const mod = await loadModule();
  await mod.default();
  const engine = mod.Engine.from_project_json(json);
  try {
    engine.flip(horizontal);
    return engine.project_json(name);
  } finally {
    engine.free();
  }
}

/**
 * Trim uniform borders through Rust. `trimmed` is false when the document is
 * already tight, so the caller can skip a no-op history entry.
 */
export async function trimWithWasm(
  json: string,
  name: string,
  tolerance = 0,
): Promise<{ json: string; trimmed: boolean }> {
  const mod = await loadModule();
  await mod.default();
  const engine = mod.Engine.from_project_json(json);
  try {
    const trimmed = engine.trim(tolerance);
    return { json: engine.project_json(name), trimmed };
  } finally {
    engine.free();
  }
}

export const wasmRotate = rotateWithWasm;
export const wasmFlip = flipWithWasm;
export const wasmTrim = trimWithWasm;
export const wasmResize = resizeWithWasm;
export const wasmResizeCanvas = resizeCanvasWithWasm;

export async function perspectiveWithWasm(
  json: string,
  name: string,
  quad: readonly (readonly [number, number])[],
  outW: number,
  outH: number,
): Promise<string> {
  const mod = await loadModule();
  await mod.default();
  const engine = mod.Engine.from_project_json(json);
  try {
    engine.perspective(quad.flatMap((p) => [p[0], p[1]]), outW, outH);
    return engine.project_json(name);
  } finally {
    engine.free();
  }
}

export const wasmPerspective = perspectiveWithWasm;

export const wasmDuplicate = duplicateLayerWithWasm;
export const wasmAddLayer = addLayerWithWasm;
export const wasmDeleteLayer = deleteLayerWithWasm;
export const wasmRenameLayer = renameLayerWithWasm;
export const wasmSetLayerEffects = setLayerEffectsWithWasm;
export const wasmLayerVisible = setLayerVisibleWithWasm;
export const wasmLayerLocked = setLayerLockedWithWasm;
export const wasmSetLayerBlend = setLayerBlendWithWasm;
export const wasmNewGroup = newGroupWithWasm;
export const wasmGroupLayer = groupLayerWithWasm;
export const wasmUngroup = ungroupWithWasm;
export const wasmMoveLayer = moveLayerWithWasm;
