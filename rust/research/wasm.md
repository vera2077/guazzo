# guazzo-wasm: choosing the wasm-bindgen data boundary

Porting the image engine to Rust/wasm behind the *existing* TS UI, in two hosts: Tauri/**WebView2** and a
**browser single-file build**. The engine owns 256×256 RGBA tiles (256·256·4 = **262,144 B**), documents up
to 30k×30k (≈**13,924 tiles**, ≈**3.6 GB** of pixels), and a `Document`/`Layer`/`TileGrid`/`SelectionMask`/
`History` graph. The UI reads/writes pixels, queries layer properties, and renders a viewport at
interactive rates.

> Docs moved: `rustwasm.github.io/docs/wasm-bindgen/...` now 404s and the site is unmaintained. Use the
> guide [wasm-bindgen.github.io/wasm-bindgen](https://wasm-bindgen.github.io/wasm-bindgen/), rustdoc
> [docs.rs/wasm-bindgen](https://docs.rs/wasm-bindgen/), and book [rustwasm.github.io/docs/book](https://rustwasm.github.io/docs/book/).

## 1. Passing typed arrays (pixels)

Four shapes, only one zero-copy:

- **`&[u8]` / `&mut [u8]` params copy.** A JS `TypedArray` passed to a slice parameter is copied *into* wasm
  memory for the call; `&mut [u8]` accepts only a `TypedArray` and copies results back; plain number arrays
  are copied too. [number-slices.html](https://wasm-bindgen.github.io/wasm-bindgen/reference/types/number-slices.html)
- **`Vec<u8>` / `Box<[u8]>` returns copy.** "Owned typed-array return values (Rust `Vec<u8>`, `Box<[u8]>`,
  and friends) are always copied out of the Wasm memory into a fresh, non-shared `ArrayBuffer`."
  [cli.html](https://wasm-bindgen.github.io/wasm-bindgen/reference/cli.html#--ts-typed-array-buffers),
  [boxed-number-slices.html](https://wasm-bindgen.github.io/wasm-bindgen/reference/types/boxed-number-slices.html)
  A tile as `Vec<u8>` costs a 262 KB memcpy per tile per frame — fine for load/save, wrong per viewport frame.
- **`js_sys::Uint8Array` / `Uint8ClampedArray` params are opaque JS handles.** `to_vec()` copies into Rust;
  `Uint8Array::view(&[u8])` is the *unsafe, no-copy* hatch: "This view does not copy the underlying data…
  Views into WebAssembly memory are only valid so long as the backing buffer isn't resized in JS. Once this
  function is called any future calls to `Box::new` (or malloc of any form) may cause the returned value
  here to be invalidated." It is also "disconnected from the input slice's lifetime".
  [js_sys::Uint8Array::view](https://docs.rs/js-sys/latest/js_sys/struct.Uint8Array.html#method.view)
- **`wasm_bindgen::memory()` → `WebAssembly.Memory` → JS view** is the safe half of that pair. `memory()`
  "Returns a handle to this Wasm instance's `WebAssembly.Memory`."
  [wasm_bindgen::memory](https://docs.rs/wasm-bindgen/latest/wasm_bindgen/fn.memory.html) From Rust,
  `Uint8ClampedArray::new_with_byte_offset_and_length(&buffer, offset, len)` is documented as a *view* over
  the buffer, not a copy.
  [js_sys::Uint8ClampedArray](https://docs.rs/js-sys/latest/js_sys/struct.Uint8ClampedArray.html#method.new_with_byte_offset_and_length)

**Growth detaches views (normative).** The JS API spec's "refresh the Memory buffer" step detaches the old
fixed-length buffer with `Perform ! DetachArrayBuffer(buffer, "WebAssembly.Memory")`; only the newer
`toResizableBuffer()`/`toFixedLengthBuffer()` yield length-tracking/fixed buffers instead. `Memory.grow` and
constructor allocation failure throw `RangeError`.
[WebAssembly JS API](https://webassembly.github.io/spec/js-api/#dom-memory-grow) So any view the UI holds
over `memory.buffer` dies as soon as Rust allocates enough to grow — exactly what the unsafe docs above
warn from the Rust side.

**Alignment.** Typed-array views take `(buffer, byteOffset, length)` and ECMAScript rejects a `byteOffset`
that is not a multiple of the element size with `RangeError`
[ECMA-262 %TypedArray%](https://tc39.es/ecma262/#sec-typedarray-buffer-byteoffset-length). Pages are 64 KiB
([JS API spec](https://webassembly.github.io/spec/js-api/)); keep tile bases 4-byte aligned so the UI can use
`Uint32Array` for bulk work and `Uint8ClampedArray` for `ImageData`.

```rust
#[wasm_bindgen]
impl Engine {
    // tile_ptr(&self, doc, layer, tx, ty) -> Result<u32, JsValue>  // arena offset, no copy
    pub fn viewport_view(&mut self, doc: u32, x: i32, y: i32, w: u32, h: u32)
        -> Result<js_sys::Uint8ClampedArray, JsValue>
    {
        let (ptr, len) = self.composite_into_scratch(doc, x, y, w, h)?; // writes in place
        let buffer = js_sys::Reflect::get(&wasm_bindgen::memory(), &"buffer".into())?;
        Ok(js_sys::Uint8ClampedArray::new_with_byte_offset_and_length(&buffer, ptr, len as u32))
        // JS: new Uint8ClampedArray(memory.buffer, ptr, 262144) or wrap in ImageData(w, h)
    }
}
```

Rules: hand the view out only *after* all allocation for that operation; bump an `epoch: u32` on every
export that may allocate and have the JS wrapper rebuild views when it changes; Rust never retains the view.
The alternative, `--no-growable-memory` ("Set maximum size of the linear memory to its initial size,
disallowing memory growth") [lld WebAssembly](https://lld.llvm.org/WebAssembly.html), makes views
permanently valid but commits the whole arena up front.

## 2. Class bindings, handles, lifetimes

`#[wasm_bindgen] pub struct` becomes a generated JS `class` with opaque pointer semantics; **passing an
instance by value moves it into Rust**, leaving the JS object empty "as if `.free()` had been called" —
later use throws `Attempt to use a moved value` (`--debug`) or `null pointer passed to rust`. Non-`Copy`
public fields need `getter_with_clone`, which clones on every read; never expose tile data that way.
[exported-rust-types.html](https://wasm-bindgen.github.io/wasm-bindgen/reference/types/exported-rust-types.html)

- **One long-lived handle, not many.** Create a single `Engine` at module scope (React context value, not
  render). Every `Document`/`Layer`/`Tile` interaction is a method call on it — the graph survives thousands
  of JS calls with one `free()`.
- **`free()` is manual, GC is a fallback.** With `FinalizationRegistry` a forgotten object is eventually
  reclaimed; otherwise "You could forget to call `.free()` on a JS object, leaving the Rust memory
  allocated." `Closure::forget`/`into_js_value` leak by design.
  [weak-references.html](https://wasm-bindgen.github.io/wasm-bindgen/reference/weak-references.html) Treat
  `free()` as teardown; don't rely on GC timing for a 3.6 GB working set.
- **Re-entrancy is a runtime panic, not a compile error.** A `&mut self` method that synchronously calls
  back into JS which calls another method on the same object trips the borrow guard with the official error
  `recursive use of an object detected which would lead to unsafe aliasing in rust`
  ([issue #1578](https://github.com/wasm-bindgen/wasm-bindgen/issues/1578)). Callbacks from Rust must
  *queue* work for JS to drain. The maintainer fix is to stop exposing `&mut self` and return/consume values
  ([discussion #3660](https://github.com/wasm-bindgen/wasm-bindgen/discussions/3660)).
- **Panics abort by default.** "By default, when a Rust function exported to JavaScript panics, Rust will
  abort and any allocated resources will be leaked." Catching as `PanicError` needs nightly, `-Zbuild-std`,
  `panic=unwind` and an EH-capable runtime
  ([catch-unwind.html](https://wasm-bindgen.github.io/wasm-bindgen/reference/catch-unwind.html)). Even then
  hard aborts (`unreachable`, stack overflow, OOM) are uncatchable and **poison the instance**: later calls
  throw `"Module terminated"`, recoverable only via `set_on_abort` + `schedule_reinit()`; with `panic=abort`
  that machinery is absent unless you pass `--force-enable-abort-handler`
  ([handling-aborts.html](https://wasm-bindgen.github.io/wasm-bindgen/reference/handling-aborts.html),
  [cli.html](https://wasm-bindgen.github.io/wasm-bindgen/reference/cli.html)). Add
  `console_error_panic_hook` so a trap logs a Rust message, not `RuntimeError: unreachable executed`
  ([Rust wasm book: debugging](https://rustwasm.github.io/docs/book/reference/debugging.html)).

Pattern that survives all of it: JS surface is **one** `Engine`; the graph lives inside behind `u32` ids;
fallible methods return `Result<T, JsValue>`, which "throws an exception in JS with `error`" on `Err`
([types/result.html](https://wasm-bindgen.github.io/wasm-bindgen/reference/types/result.html)). JS holds
numbers, not Rust objects, so nothing can be moved, double-freed, or kept across a reinit.

## 3. Function-call overhead and batching

wasm-bindgen publishes no per-call figure; the docs only document what each call does (marshalling, handle
checks, copies). Budget by measurement: instrument a loop with `performance.now()`, whose resolution is
"limited to 100 microseconds or more" and only reaches ~5 µs once cross-origin isolated
([web.dev: COOP/COEP](https://web.dev/articles/coop-coep)) — measure per-*batch* latency, not one call.

- Per-pixel getters are worst: 65,536 calls per 256² tile, each paying JS→wasm entry plus glue, vs one 262 KB
  transfer.
- Return whole buffers/views instead of scalars: `tile_ptr`/`viewport_view` (§1) makes per-frame cost O(1)
  crossings, not O(pixels).
- Batch mutations: `apply_ops(doc, ops: &[u8])` or one `commit_tile(doc, layer, tx, ty, &[u8])` per edited
  tile — a brush stroke becomes one call per pointer-up, not per pointer-move.
- Pass the destination *in*: `&mut [u8]` copies back, but a view plus in-place write (`composite_into_scratch`)
  copies nothing.
- **serde-wasm-bindgen** is the preferred structured path — "much smaller code size overhead than JSON, and,
  in most common cases, provides much faster serialization/deserialization" — but it builds real JS
  objects/Maps/arrays: no zero-copy, and `serde_bytes` maps to a copied `Uint8Array`
  ([serde-wasm-bindgen docs](https://docs.rs/serde-wasm-bindgen/latest/serde_wasm_bindgen/)). Use it for
  `layer_props()`, `history_list()`, selection masks; never for tile pixels.

## 4. Strings and UTF-16

- `&str`/`String` cross by **copying with `TextDecoder`/`TextEncoder`**; JS strings are UTF-16 and may hold
  unpaired surrogates, which `TextEncoder` replaces with U+FFFD, so the Rust string can differ from JS
  ([types/str.html](https://wasm-bindgen.github.io/wasm-bindgen/reference/types/str.html),
  [types/string.html](https://wasm-bindgen.github.io/wasm-bindgen/reference/types/string.html)).
- To skip the copy and the lossy round-trip use `js_sys::JsString` (stays in the JS heap); `JsString::iter`
  yields `u16` and "preserves everything including unpaired surrogates"; `JsString::is_valid_utf16` tests
  validity ([types/str.html](https://wasm-bindgen.github.io/wasm-bindgen/reference/types/str.html)).
- Offsets: JS indices are UTF-16 code units, Rust `str` indices are UTF-8 bytes — convert with
  `str::encode_utf16` ([std docs](https://doc.rust-lang.org/std/primitive.str.html#method.encode_utf16)) and
  map JS offsets to chars before slicing; slicing at a non-char boundary panics, i.e. aborts here (§2).
- Risky fields: layer names, file paths, text layers (IME can emit lone surrogates). Accept `&JsString`,
  validate with `is_valid_utf16`, fall back to lossy only for display.

## 5. Threads, SharedArrayBuffer, WebView2

- Wasm threads need Web Workers, a **shared** `WebAssembly.Memory` (`.buffer` is a `SharedArrayBuffer`) and
  wasm atomics; "Rust's standard library does not support `std::thread` on wasm32-unknown-unknown" — use a
  pool such as `wasm-bindgen-rayon`
  ([web.dev: WebAssembly threads](https://web.dev/articles/webassembly-threads)).
- `SharedArrayBuffer` requires **cross-origin isolation** via `Cross-Origin-Opener-Policy: same-origin` +
  `Cross-Origin-Embedder-Policy: require-corp` on the top-level document and workers; check
  `self.crossOriginIsolated` ([web.dev: COOP/COEP](https://web.dev/articles/coop-coep)).
- **Tauri/WebView2 can.** Tauri v2's `app.security.headers` reference shows exactly this pair "to allow for
  the use of `SharedArrayBuffer`" and states headers are sent on every response of the built-in protocol
  ([Tauri config reference](https://v2.tauri.app/reference/config/)). Two gaps: the config covers the
  `tauri://` protocol, so the **dev server** needs its own headers (Vite `server.headers`,
  [Vite docs](https://vite.dev/config/server-options#server-headers)); and the packaged origin may be
  `tauri://localhost` or `http://tauri.localhost`, so verify `crossOriginIsolated === true` in the real build.
- Edge/WebView2 gate SAB on isolation; the enterprise policy `SharedArrayBufferUnrestrictedAccessAllowed`
  exists to "specif[y] whether SharedArrayBuffers can be used in a non cross-origin-isolated context"
  ([Microsoft Edge policy docs](https://learn.microsoft.com/en-us/deployedge/microsoft-edge-policies/sharedarraybufferunrestrictedaccessallowed)).
  Don't design on it: machine policy, not app config.
- **The single-file browser build cannot use SAB.** A `file://`/self-contained document has no response
  headers, so it cannot be cross-origin isolated
  ([web.dev: COOP/COEP](https://web.dev/articles/coop-coep)); ship a single-threaded build of the module.
- Alternatives that work in both: **Web Workers + separate wasm instances**, one per tile band, exchanging
  owned tile `ArrayBuffer`s via transfer (a transfer moves the buffer, no copy) — parallelism without SAB,
  and per-tile parallelism matches the model (no giant framebuffer). Tauri also offers host-side shared
  buffers (`CoreWebView2.PostSharedBufferToScript`,
  [MS docs](https://learn.microsoft.com/en-us/dotnet/api/microsoft.web.webview2.core.corewebview2.postsharedbuffertoscript)),
  but that is not portable.

## 6. Memory limits and streaming

- **4 GiB is the hard wasm32 ceiling.** "The new 4GB limit is the largest amount of memory possible with
  32-bit pointers, which is what WebAssembly currently supports"; the old limit was 2 GB and 2–4 GB is
  **opt-in** at link time ([V8: up to 4GB of memory](https://v8.dev/blog/4gb-wasm-memory)).
- **2 GB is the practical default.** Emscripten's `MAXIMUM_MEMORY` defaults to 2 GB ("we can grow up to 2GB
  but no higher… To use more than 2GB, set this to something higher, like 4GB") because >2 GB heaps need
  unsigned pointer handling and historically few VMs supported them
  ([Emscripten settings](https://emscripten.org/docs/tools_reference/settings_reference.html#maximum-memory)).
- **3.6 GB of document cannot live in wasm.** 30k×30k RGBA ≈ 3.6 GB — the address-space ceiling before the
  engine, cache, history and JS heap. It also dwarfs GPU defaults (`maxBufferSize` 256 MiB,
  `maxStorageBufferBindingSize` 128 MiB, `maxTextureDimension2D` 8192)
  ([WebGPU spec, limits](https://www.w3.org/TR/webgpu/#limits)).
- So **stream tiles**: bounded LRU tile cache (e.g. 4–8k tiles ≈ 1–2 GB) keyed by `(doc, layer, tx, ty)`;
  composite only viewport tiles (1920×1080×4 ≈ 8.3 MB) into one reusable scratch buffer; evict to
  disk/IndexedDB or re-decode. History stores tile *diffs* (dirty rects), not snapshots.
- Allocate deliberately: set `--initial-memory`/`--max-memory` at link time
  ([lld WebAssembly](https://lld.llvm.org/WebAssembly.html)); failed allocation is a `RangeError`
  ([JS API spec](https://webassembly.github.io/spec/js-api/#dom-memory-grow)) — but an abort inside wasm
  poisons the instance (§2), so treat it as recoverable and shrink the cache. V8: "start with an initial
  memory that is as small as possible, and grow if necessary; and if you allow growth, gracefully handle
  the case of a `malloc()` failure" ([V8](https://v8.dev/blog/4gb-wasm-memory)).

## 7. Testing: same module under Node and WebView2

- `wasm-pack test --node` runs `#[wasm_bindgen_test]` on Node.js; browser-only tests opt in with
  `wasm_bindgen_test_configure!(run_in_browser)` and run headless; a panic surfaces as
  `RuntimeError: unreachable` with a wasm stack (`__rust_start_panic`), so add `console_error_panic_hook`
  ([wasm-bindgen-test usage](https://wasm-bindgen.github.io/wasm-bindgen/wasm-bindgen-test/usage.html),
  [debugging](https://rustwasm.github.io/docs/book/reference/debugging.html)).
- For recorded cases build with `wasm-bindgen --target nodejs` — "Loadable via `require` as a Node.js
  CommonJS module" — and compare golden tiles in a plain test runner; `web` instead emits an ES module with
  manual `init()` ([deployment.html](https://wasm-bindgen.github.io/wasm-bindgen/reference/deployment.html)).
- The WebView2 path is not unit-testable in Node: drive the real UI with Tauri WebDriver (`tauri-driver` /
  WebdriverIO `@wdio/tauri-service`, which "works on Windows, Linux, and macOS") and assert pixels read
  back through the same `viewport_view()` ([Tauri: WebDriver](https://v2.tauri.app/develop/tests/webdriver/)).
- Split the workspace: `guazzo-core` (pure Rust, `cargo test` on host, no `wasm-bindgen` types) and
  `guazzo-wasm` (thin façade, ids + views). The façade only marshals, so the hard-to-test surface stays
  small and golden tests compare `guazzo-core` composites against the TS engine's recorded output.

## 8. Semantic traps at the boundary

| Trap | What actually happens | Rule |
| --- | --- | --- |
| `u32` params from JS | JS numbers are f64; `-1` or `2**32` is silently truncated/wrapped into the i32 param. | Validate ranges in Rust; take `i32`/`u32`, never `usize` for ids. |
| 64-bit ids | `u64`/`usize` are `number` only in the safe-integer range (`bigint` only on deserialize) — [serde-wasm-bindgen](https://docs.rs/serde-wasm-bindgen/latest/serde_wasm_bindgen/). | Keep ids `u32`; explicit `bigint` handling if `u64` is unavoidable. |
| `f32` scale/zoom | f64→f32 narrowing is silent; `NaN`/`±Infinity` are valid f32 and poison tile math. | Reject non-finite floats (`f32::is_finite`). |
| `undefined` vs `null` | `Option::None`/`()` map to `undefined`, `null` accepted inbound — [serde-wasm-bindgen](https://docs.rs/serde-wasm-bindgen/latest/serde_wasm_bindgen/); `JsValue::NULL` ≠ `UNDEFINED`. | One sentinel per field, normalized in the façade. |
| Exceptions vs `Result` | `Err(e)` throws in JS; a Rust `panic` is an abort (§2), not an exception. | Every fallible export returns `Result<_, JsValue>`. |
| Moved/freed handles | By-value pass empties the JS object; later use throws `Attempt to use a moved value` / `null pointer passed to rust` — [exported-rust-types](https://wasm-bindgen.github.io/wasm-bindgen/reference/types/exported-rust-types.html). | JS holds `u32` ids, never Rust objects; never pass `Engine` by value. |
| Leaked handles | Forgotten `.free()` keeps Rust memory allocated; GC timing is not a contract — [weak-references](https://wasm-bindgen.github.io/wasm-bindgen/reference/weak-references.html). | Explicit teardown in the same effect that creates the engine. |
| Text encoding | Lone surrogates become U+FFFD via `String`; UTF-16 vs UTF-8 offsets mismatch — [types/str.html](https://wasm-bindgen.github.io/wasm-bindgen/reference/types/str.html). | `JsString` + `is_valid_utf16`; never slice by JS offset. |
| Detached views after growth | Reallocation detaches the old `memory.buffer`, so cached views go stale — [JS API spec](https://webassembly.github.io/spec/js-api/). | Epoch counter or `--no-growable-memory` ([lld](https://lld.llvm.org/WebAssembly.html)). |

## 9. Recommended shape for `guazzo-wasm`

```text
thin wasm-bindgen surface                 JS side (existing TS UI)
──────────────────────────────            ─────────────────────────
Engine (one opaque class)                 const engine = new Engine();  // module/context singleton
  new()
  create_document(w,h) -> doc_id          // u32, not an object
  layer_props(doc, layer) -> JsValue      // serde-wasm-bindgen, cold path
  tile_ptr(doc, layer, tx, ty) -> u32     // pixel read/write, no copy
  viewport_view(doc, x, y, w, h)          // -> Uint8ClampedArray -> new ImageData(w,h) -> putImageData
       -> Uint8ClampedArray
  composite_into_scratch(...) -> ptr      // Rust writes, JS views
  commit_tile(doc, layer, tx, ty, &[u8])  // one copy in, per edited tile
  apply_ops(doc, ops_packed: &[u8])       // brush stroke / history batch
  undo(doc) / redo(doc) -> u32            // History lives in Rust
```

Principles: one opaque `Engine`; `u32` ids for the graph; coarse operations (tile, viewport, op batch);
zero-copy views over a pre-reserved arena; `Result` everywhere; no Rust→JS callbacks (queue, don't
re-enter); a wasm-agnostic `guazzo-core` underneath.

**Three riskiest unknowns to prototype first**

1. **Cross-origin isolation in the packaged app.** Does `app.security.headers` COOP/COEP reach the document
   in WebView2 for both `tauri://localhost` and `http://tauri.localhost`, and is `self.crossOriginIsolated`
   true in release builds? Fallback: worker pool with transferables.
2. **Real memory ceiling and failure mode.** Can cache + scratch stay under ~1.5 GB for a 30k×30k document,
   and what does the first failed allocation look like (catchable `RangeError` vs poisoned instance)? Does
   `--max-memory` over-reserve in WebView2? Prototype eviction under load.
3. **View-invalidation discipline at interactive rates.** Prove no path can grow memory while JS holds a
   view, and that epoch rebuilds cost less than a copy per frame; otherwise switch to `--no-growable-memory`
   and measure startup commit.

- One `Engine` handle plus `u32` ids: the graph stays in Rust and JS never holds an object that can be moved,
  freed twice, or survive a reinit ([exported-rust-types](https://wasm-bindgen.github.io/wasm-bindgen/reference/types/exported-rust-types.html)).
- Pixels cross as **views over a pre-reserved, ideally non-growing** memory; every other path costs one copy
  in or out, and none copies per pixel ([js_sys::Uint8Array::view](https://docs.rs/js-sys/latest/js_sys/struct.Uint8Array.html#method.view), [lld](https://lld.llvm.org/WebAssembly.html)).
- The viewport is composited in Rust into one scratch buffer and wrapped as `ImageData`; no per-pixel
  getters/setters and no `Vec<u8>` per frame ([cli.html](https://wasm-bindgen.github.io/wasm-bindgen/reference/cli.html#--ts-typed-array-buffers)).
- Every fallible export returns `Result<_, JsValue>`; panics/OOM are treated as instance-poisoning aborts, so
  they are designed out and hooked (`console_error_panic_hook`, `set_on_abort`)
  ([handling-aborts.html](https://wasm-bindgen.github.io/wasm-bindgen/reference/handling-aborts.html),
  [catch-unwind.html](https://wasm-bindgen.github.io/wasm-bindgen/reference/catch-unwind.html)).
- Threads come later: worker pool with per-tile transfer first; SAB/`wasm-bindgen-rayon` only after the
  packaged WebView2 build proves isolation, and the single-file build ships single-threaded
  ([web.dev: threads](https://web.dev/articles/webassembly-threads), [web.dev: COOP/COEP](https://web.dev/articles/coop-coep)).
