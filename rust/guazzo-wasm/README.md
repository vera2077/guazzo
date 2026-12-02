# guazzo-wasm

Experimental WASM front door for the ported engine. It exposes one opaque
`Engine` handle so JavaScript never sees Rust object graphs. Frames are copied
through a caller-owned `Uint8Array` via `composite_into`.

```bash
node build.mjs
node test-engine.cjs        # Node bindings smoke
node conformance.mjs      # 79 TS-vs-Rust byte-identical cases
```

The generated `pkg/` (Node) and `pkg-web/` (browser) are build artifacts and are
git-ignored. The browser adapter `src/engine/wasm.ts` uses `pkg-web/` for the
opt-in Export As, Flatten Image, Merge Down, Duplicate Layer, Add Layer, Delete Layer, layer visibility/lock/blend, group authoring (New Group / Group Layers / Ungroup), layer raise/lower, Image rotate/flip/resize and Trim paths; without the `engine=wasm` switch (or if loading fails)
the UI keeps using the TypeScript compositor. The native egui shell in
`../guazzo-app` remains the running desktop application.
