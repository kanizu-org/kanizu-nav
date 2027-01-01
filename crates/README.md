# Sta.Navi shared Rust workspace

Block 2 is the shared core, Block 3 the renderer on top of it, Block 4
the strangler gateway & CDN publisher, and Block 5 the positioning engine beside it.
The native map view the Block 6 shells embed, `KnzMap`, is the renderer behind
the same C ABI as the core ([below](#the-map-view-behind-the-c-abi-knzmap)).

| Crate | Role |
|---|---|
| `knz-core` | Pure-compute, synchronous core: `.knznav` reader, CSR graph + overlay mask + A*, bilingual POI search, guidance and route tracking. No async runtime, no network, no text shaping, no clock. |
| `knz-nav` | Active navigation (`Trip`), on top of `knz-core`: a state machine fed with position estimates, ticks and commands that produces `NavState` snapshots (phase, banner, countdown, spoken and haptic cues, prompts for rerouting, wrong floor and arrival) and the `Copy` `NavView` the map reads. Also paces the demo walk. A crate of its own so that it compiles for size while `knz-core` compiles for speed. No clock, no `unsafe`. Exposed through `knz-ffi` as `nav.*`. |
| `knz-ffi` | The one native library clients link: C ABI (default), UniFFI (`--features uniffi`), wasm-bindgen (`--features wasm`). All three are shells over one JSON bridge. `--features render` adds `knz_map_*` to the C ABI: the map view over a `CAMetalLayer` or an `ANativeWindow`, linking `knz-scene` and `knz-render` into the same library. `--features web-gpu` or `--features web-gl` adds the same map to the wasm surface, on a canvas, one module per browser backend ([below](#the-map-on-the-web-knzmap-in-wasm)). |
| `knz-scene` | Pure-Rust scene layer (Block 3): GLB / `.knznav` v1.0–v1.2 geometry decoder with a native `EXT_meshopt_compression` decoder, parametric circulation and prop instances, camera, cutaway / ghost / explode state, route ribbon with origin / destination pins, CPU picking of units and POI labels, label anchors with slab occlusion, the traveller's position anchor. Works in logical points: a `Viewport` carries physical pixels, a scale factor and the padding other UI covers. Emits a GPU-agnostic `FrameSnapshot`. No GPU dependency, no C or C++, no `unsafe`. |
| `knz-position` | Tiered indoor positioning (Block 5, ADR-05): Tier 0 manual pin, platform / gate quick-pick, QR / NFC sign anchors (prefix forms and `knznav://anchor?…` / `stanavi://anchor?…` URIs) with barometer calibration, route scrubbing; Tier 1 train-piston-hardened barometer filter (time-weighted 6 s median, so irregular burst sampling cannot bias it) and a topology-locked HMM over the CSR graph and the live overlay mask, fed by PDR steps; Tier 2 radio fusion (BLE, Wi-Fi RTT with a dual-start range solver and area-equivalent accuracy, Apple Indoor, GNSS) behind Mahalanobis and wrong-floor gates. Every input carries the caller's timestamp; every estimate carries the fence and a sequence number. Pure compute, no clock, no `unsafe`; builds for `wasm32-unknown-unknown`. Exposed through `knz-ffi` as `position.*`; while guidance is active every fresh estimate also returns `route_progress` (`PositionEstimate::to_tracker_observation()` feeds the session's `RouteTracker`). |
| `knz-render` | wgpu backend (Block 3): turns `SceneAssets` + `FrameSnapshot` into the sunlit maquette, offscreen (headless PNG export) or through a `SurfacePresenter` to a swapchain the host owns, in whatever colour format that swapchain speaks. Runs inside WebGL2 downlevel limits. No `unsafe`. |
| `nav-gateway` | Strangler gateway & CDN publisher (Block 4, ADR-04): `axum` service fronting legacy `v0200` upstreams, per-station 2D Helmert alignment (`< 1 m` RMS gate) with floor- and `rflag`-locked snap fallback, Ed25519-signed `catalog.json`, `directory.json`, `overlay.json`, emergency overrides, SQLite/in-memory repositories + PostgreSQL SQL migrations, and hash-chained audit log. Strictly isolated from the 6 client crates (`workspace_isolation`). See [nav-gateway/README.md](nav-gateway/README.md). |

## Core commands

```sh
cargo test --workspace                 # synthetic fixtures only; works offline
cargo test -p knz-ffi --features render   # + the KnzMap C ABI, driven without a GPU
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy -p knz-ffi --features render --all-targets -- -D warnings
cargo build --release                  # libknz_ffi.a / libknz_ffi.so
crates/knz-ffi/size-gate.sh            # ADR-01: linked size, core <= 2.0 MB, core + render < 6.0 MB
crates/knz-ffi/symbol-parity.sh        # exported knz_* symbols == include/knz_ffi.h
crates/knz-ffi/wasm-smoke.sh           # builds the WASM surfaces (core, both map modules) and drives them under Node
crates/knz-ffi/browser-smoke.sh        # the map in headless Chromium (WebGPU, WebGL2) and Firefox (WebGL2)
crates/knz-ffi/wasm-size-gate.sh       # brotli size of the web modules: core <= 400 kB, WebGPU map <= 650 kB, WebGL2 map <= 1.1 MB
                                       # both gates: `transit` checks the builds with trains, which have their own budgets
cargo check -p knz-ffi --features render --target aarch64-linux-android   # and aarch64-apple-ios
wasm-pack build crates/knz-ffi --target web -- --no-default-features --features wasm
crates/knz-ffi/web/build.sh            # the two map modules for the browser, into crates/knz-ffi/web/pkg-{webgpu,webgl2}
```

On a machine whose `cargo` is a wrapper that forces a native linker (mold),
wasm32 does not link through it: the scripts above put rustup's
`~/.cargo/bin` first on `PATH` when it exists, and so should a manual
`wasm-pack` build.

`cargo run -p knz-scene --features testkit --example knz_scene_fixture -- OUT.knznav` writes
the synthetic four-storey interchange, with real floor meshes, for a map view to draw; the
Android shell ([`apps/android`](../apps/android/README.md)) bundles it.

`wasm-smoke.sh` runs against the synthetic demo station, which
`cargo run -p knz-core --features testkit --example knz_fixture -- OUT.knznav`
also writes to disk for a Swift or Kotlin harness.

## Benchmark and verification harness

`knz_bench` opens packages read-only and checks the latency gates (A* < 5 ms,
search < 2 ms), zero-copy mesh slices, and the step-free safety contract. It
reports each package under the label you give it and never prints a path, an
id, a name or a coordinate from inside a package.

```sh
# Synthetic stations built in memory:
cargo run --release -p knz-core --features testkit --example knz_bench

# Your own packages (also via KNZ_BENCH_PACKAGES="Pkg-S=/path/a.knznav:Pkg-M=/path/b.knznav"):
cargo run --release -p knz-core --features testkit --example knz_bench -- Pkg-S=/path/a.knznav /path/b.knznav
```

The exit status is non-zero when a check fails or a gate is missed.

## Design notes

- **Packages are immutable.** `LoadedPackage` is opened once (mmap, owned
  bytes, or an `ArchiveSource` that keeps the archive elsewhere), verified,
  indexed and then shared behind an `Arc`. GLB meshes are slices of the
  archive memory, or copies read out of a source one entry at a time; a floor
  mesh shared by several levels is one slice. A new package is a new `Arc`
  with a higher `package_generation`.
- **Overlays never touch the graph.** Outages, one-tap blocks, escalator
  direction and congestion live in a per-session `GraphOverlayMask`. Every
  result carries a `Fence { package_generation, overlay_revision }` so a UI
  can drop answers computed against an older state.
- **Step-free is a hard filter, not a cost** (ADR-05). A `StepFree` request
  is answered with a route that has no steps, or with a typed refusal
  (`StepFreeBlockedByOutage` naming the blocking assets, or `NoRoute`). The
  refusal may say that a stepped alternative exists; it never returns one.
  Stairs and escalators are stepped whatever the package says: an edge of
  either kind flagged `step_free` is loaded as stepped, with a warning.
- **An elevator ride waits once.** The call-and-wait time is charged per
  ride, not per floor passed. The search runs over `(node, riding)` states,
  so A* stays exact; a stop shared by two elevators ends the ride.
- **Connectors without an id are counted.** An edge with no `asset_id`,
  `connector_id`, `stair_assembly_id`, `unit_id` or `key` gets a derived
  `edge:<id>` key that a one-tap report can block but a server overlay
  cannot name. `info.anonymous_connectors` and a load warning say how many.
- **A session takes a package update between trips.** `stage_package_update`
  parks a newer package beside the trip in progress; `commit_staged_package`
  swaps it in with a newer fence, carries the traveller's own blocks over
  and leaves the overlay stale until it is applied again. `FenceTracker`
  drops callbacks whose fence is older than one already accepted.
- **The core never reads a clock.** Callers pass `now_unix_ms`; an overlay
  older than ten minutes, expired or missing sets `stale_overlay_warning` on
  every outcome while its outages keep masking.
- **One JSON bridge for every binding.** Requests and results cross the FFI as
  JSON through `Session::call(method, payload)`; mesh bytes cross as pointers
  (C, wasm) or file offsets (UniFFI, and `glbRange` / `floorGlbRange` on the
  web, for views over the buffer the app fetched). Adding a method does not
  change the ABI.

# Unified 2D / 3D renderer (Block 3)

```sh
# The synthetic interchange in three views (+ a ghosted cutaway), as PNGs:
cargo run --release -p knz-render --example knz_render_synthetic -- OUT_DIR [--legacy] [--size WxH]

# Kill gates on your own packages (read-only; labels, counts and timings only, no image written):
cargo run --release -p knz-render --example knz_render_bench -- Pkg-S=/path/a.knznav /path/b.knznav
```

`knz_render_bench` measures open + decode + upload + first frame (< 800 ms),
a 120-frame orbit / tilt / explode run with the route ribbon active
(>= 50 fps p50, <= 25 ms p95), the same run zoomed in, CPU pick latency
(< 1 ms), draw calls, triangles and GPU memory, and repeats the run on the
OpenGL ES backend when the machine has one. Frame times are offscreen: each
frame is timed until the GPU has finished it, with no swapchain or vsync.

Render tests need a GPU adapter and skip without one; `KNZ_REQUIRE_GPU=1`
turns a missing adapter into a failure. Shader tests need none: they
validate the WGSL and translate every entry point to GLSL ES 3.00.

## The scene / render boundary (ADR-03, Plan B)

`knz-scene` decides *what* is on screen; `knz-render` only knows *how* to put
it on a GPU. Two plain-data types cross the boundary:

- **`SceneAssets`**, once per package: mesh chunks in one 20-byte vertex
  layout (`i16 × 3` position, `i8 × 3` normal, `u8 × 4` linear colour,
  `u16` feature id + material class) with 16-bit indices and a
  dequantisation matrix, index groups tagged with the elevation band they
  occupy, prop instance batches, the pick index and label sources.
- **`FrameSnapshot`**, once per frame: camera matrices, the opaque / ghost /
  glass draw lists (mesh, index range, model matrix, opacity), the
  theme's light, prop draws, the route ribbon mesh and the highlight.

A Metal or Filament backend replaces `knz-render` and nothing else: cutaway,
ghosting, explode, picking, labels and the ribbon never touch a GPU type.

## The map view behind the C ABI (`KnzMap`)

`knz-ffi --features render` exports `knz_map_*` (declared in
`include/knz_ffi.h` under `KNZ_FFI_RENDER`): one map per view, drawing a
package to a surface the host owns and mirroring one session.

```
host view ──CAMetalLayer* / ANativeWindow*──▶ knz-ffi (c_abi::map)   the only unsafe: raw handle → wgpu::Surface
                                                │ wgpu::Surface
                                                ▼
KnzSession ──publish──▶ MapBridge ──read──▶ Map ─▶ knz-scene (points) ─▶ knz-render SurfacePresenter ─▶ swapchain
 (Mutex<Session>)      (RwLock, words)     (own Mutex)
```

- **One library, shared memory.** A map takes the `Arc<LoadedPackage>` of
  the package handle it is given, and the package caches its decoded
  `SceneAssets`: the first map of a package pays the decode, every later
  one (a view recreated on rotation) reuses it.
- **The session is never locked by a frame.** `Session::call` ends by
  publishing what a map draws — the route under guidance, metres walked,
  the latest position estimate, the blocked assets, the fence — into a
  `MapBridge`. `knz_map_render_frame` copies from it under a read lock held
  for a few words. A route being planned cannot delay a frame, and a frame
  cannot delay a sensor batch. The planned `Route` is kept (shared, not
  copied) rather than consumed by guidance, so the ribbon is built from it.
- **Points, not pixels.** `KnzViewport` carries the drawable size in
  pixels, the scale factor and the logical padding other UI covers. Labels,
  zoom tiers, framing, gestures and taps are in points and come out the
  same at 1×, 2× and 3×; `map.frame_route` fits the route into what a
  half-height bottom sheet leaves free.
- **Text stays with the platform.** Each frame writes the labels on show —
  and nothing else — into a caller-owned buffer of 20-byte `KnzLabelAnchor`
  records, most important first, so a short buffer keeps the landmarks.
  `map.labels_catalog` maps `label_id` to names, category and icon once.
  `KnzFrameOut.position` is the blue dot: screen position, accuracy radius,
  heading, and whether its storey is on show.
- **Lifecycle is synchronous where the OS demands it.**
  `knz_map_set_suspended(1)` and `knz_map_detach_surface` wait for the GPU
  to go idle before they return, the latter then drops the swapchain: iOS
  kills an app that draws in the background, and Android frees the window
  when `surfaceDestroyed` returns. Detach is idempotent; device, pipelines
  and uploaded meshes survive it.
- **A frame says how soon it wants another.** `pacing` is 0 (idle: pause
  the display link), 1 (only route chevrons flow: 30 fps) or 2 (camera or
  storeys animating). Under reduced motion the chevron clock stands still.
- **The swapchain's format, not ours.** `Renderer::new` takes the colour
  format. An sRGB format is used as is (`Bgra8UnormSrgb` on Metal renders
  the same pixels as `Rgba8UnormSrgb`); a linear-only surface gets an sRGB
  view, or, where the backend has none, sRGB encoding in the fragment
  shaders. Multisample colour is discarded after the resolve, which keeps
  it in tile memory on mobile GPUs.
- **The ABI defends itself** (version 2). Growable structs lead with
  `struct_size`; out-parameters are zeroed on entry; a null pointer with a
  length, or a payload above the cap, is refused before a byte is read;
  a label buffer is size-checked before it is zeroed, bytewise, and need
  not be aligned. Non-finite gesture and time values are ignored, as is a
  gesture whose finite values would overflow the view; a viewport outside
  0.05–64 px/pt or 65 536 pt a side is refused, which also bounds the label
  grid. An attach that fails for any reason leaves the map with no surface,
  the previous one included. Panics stop at the boundary.

Not in this layer yet (Block 6 proper): fling momentum, a compass-heading
fast path, tinting of out-of-service connectors from the bridge's blocked
list, and measured label sizes from the platform's text stack. Presenting to
a real `CAMetalLayer` / `ANativeWindow` is compiled for both targets and
exercised without a surface in tests; its first on-device run is Gate B6.0.

## The map on the web (`KnzMap` in wasm)

The map of the native shells, compiled to WebAssembly: the same `Map`, scene
and renderer, drawing to a canvas with wgpu's WebGPU backend or, where the
browser has no WebGPU adapter or its WebGPU attach fails, its WebGL2 backend.
Each backend is its own module. `apps/web` draws its map with it.

| Feature | Adds |
|---|---|
| `map` | `map::Map` and its records, no binding surface (`render` and `wasm-map` both turn it on) |
| `wasm-map` | `KnzMap`, `KnzPackageBuilder`, `knzMemory` in the wasm-bindgen surface |
| `web-gpu` / `web-gl` | wgpu's `webgpu` / `webgl` backends; each implies `wasm-map`. Build one per module. |

```sh
crates/knz-ffi/web/build.sh   # both, into web/pkg-webgpu/ and web/pkg-webgl2/; or:
wasm-pack build crates/knz-ffi --release --target web --out-dir web/pkg-webgpu -- --no-default-features --features web-gpu
wasm-pack build crates/knz-ffi --release --target web --out-dir web/pkg-webgl2 -- --no-default-features --features web-gl
```

- **One module per backend, only the one that draws fetched.**
  `web/knz-web.js` is a plain ES module with no dependencies and nothing
  global, for the harness and an app alike. The caller says where the
  modules come from: `modules = { webgpu, webgl2 }`, each a function that
  resolves to that build's glue, initialised (`webModule(url)` for a URL, or
  `() => import("…/knz_ffi.js").then(initialised)` for a bundler).
  `openMapWithFallback({ modules, blob, makeCanvas, create, only, verify,
  signal })` probes `navigator.gpu.requestAdapter()` (the presence of
  `navigator.gpu` is not enough), loads the WebGPU module only when that
  resolves to an adapter and the WebGL2 module otherwise, reads the package
  into it, calls `create(module, pkg)` for the map (and its session), and
  attaches it on a fresh canvas. A WebGPU browser fetches 509 kB brotli
  and never the WebGL2 module (971 kB). `only` restricts it to one backend;
  `loadMapModule(modules, { only })` loads the likely module ahead of time;
  `attachFresh(map, backend, makeCanvas)` attaches again after a lost
  device. `KnzMap.attach(canvas, "webgpu" | "webgl2")` returns a promise;
  call `setViewport` first. `KnzMap.compiledBackends()` names the one
  backend of the module.
- **Runtime fallback across modules.** When the WebGPU attach fails (a
  device that rejects the pipelines, a canvas that cannot be used),
  `openMapWithFallback` frees the WebGPU module's map, session and package,
  removes the canvas, loads the WebGL2 module, reads the package again from
  the same `File` into it, and attaches on a fresh canvas: a canvas that once
  had a WebGPU context cannot get a WebGL2 one. A package that does not open
  fails the open on the first module; it is not the backend's fault. An
  `AbortSignal` abandons an open: what it made is freed, which cancels its
  attach.
- **The C ABI's frame loop and JSON.** `renderFrame(dt)` writes a
  `KnzFrameOut` (96 bytes) and the `KnzLabelAnchor` records (20 bytes each),
  in their C layout, to buffers in wasm memory at `framePtr()` and
  `labelsPtr()`; JavaScript reads them through `DataView`s over
  `knzMemory().buffer`, made again whenever that buffer is a new object
  (memory grew). `call(method, json)` takes the `map.*` methods of the C ABI.
  `gesture(...)` takes the seven floats of `knz_map_gesture`.
- **The archive stays in JavaScript.** `new KnzPackageBuilder(len)`
  allocates a `Uint8Array` of `len` bytes outside the wasm memory,
  `append(chunk)` copies each chunk of `file.stream()` straight into it, and
  `finish(verify)` opens the package over that array
  (`LoadedPackage::from_source`). `new KnzPackage(bytes, verify)` does the
  same with an array the page already has, and keeps a reference to it, not
  a copy. The core copies the index and each entry it reads into wasm memory
  only while it reads it: opening parses the JSON entries (and, with
  `full`, hashes every entry one at a time), and a map copies each mesh in
  while it decodes it, at `new KnzMap` and again for every renderer it
  builds. Do not write to the array while the package is open. `len` must be
  a whole number of bytes from 0 to 512 MiB (`KNZ_MAX_PACKAGE_BYTES`);
  anything else (`NaN`, a fraction, `2 ** 32 + 10`) is `invalid_argument`,
  and an array the engine cannot allocate is `out_of_memory`.
- **Views into wasm memory end with their object.** A typed array or
  `DataView` over `knzMemory().buffer` (the frame and label records) is
  invalid once the object it points into is freed (`free()`): the memory is
  reused. Make new views for a new map.
- **Nothing blocks.** The device is requested with
  `Gpu::for_surface_async`. `setSuspended(true)` and `detach()` return at
  once: the browser orders GPU work against the canvas itself. WebGL2
  (wgpu-core) settles error scopes at once, as natively. WebGPU settles them
  on a later turn of the event loop, so `attach` wraps the swapchain, the
  pipelines and the upload in error scopes and awaits them before it
  resolves: a validation or out-of-memory error rejects it with
  `gpu_validation`, the device is dropped, and `openMapWithFallback` falls
  back to the WebGL2 module. An attach superseded while it waits still drops a device that
  failed it, so the next attach opens a new one rather than reusing broken
  pipelines. Errors after that go to the device's uncaptured-error handler,
  which the map keeps for `takeGpuError()`; each device has its own, so a
  dropped device's late errors never show under the next one.
- **The newest attach wins.** A later `attach`, `detach`, `resetGpu` or
  `free()` supersedes an attach still waiting for its device: that one
  destroys the device it opened and resolves to `{"cancelled":true}`, even
  when the browser then fails to hand over a device: a superseded attach
  never rejects, so nothing falls back on a map a newer call has taken over.
  `attachFresh` removes its canvas.
- **sRGB as natively, except where the browser gets it wrong.** A WebGPU
  canvas offers `bgra8unorm` and `rgba8unorm`, the browser's preferred one
  first; the map takes that one (any other costs the browser a copy per
  frame) and draws through an sRGB view of it, as on every other backend,
  so blending and the multisample resolve work on linear values. Before the
  first attach of a new WebGPU device, the map draws 0.5 to a 1 × 1 canvas
  of the same format the way the renderer draws (4× multisampled, resolved
  through the sRGB view), in an error scope of its own, and reads it back
  through a 2D canvas. A hardware adapter gives 188, encoded. On a fallback
  adapter (SwiftShader) the resolve stores 128, the linear value. Only 180
  to 196 counts as honoured; anything else, a probe that cannot run (no
  `document`, as in a worker) or a browser that rejects the view format
  means the renderer draws to the linear format and encodes in the shaders
  instead, so translucent draws and edges blend on encoded values. The
  opaque view is unchanged. WebGL2 needs nothing.
- **Losing the GPU.** A lost WebGPU device calls the listener given to
  `onGpuLost(fn)` (not for a device the map dropped itself), so a page whose
  frame loop is idle draws a frame at once, and shows as `surface_status` 2
  (`KNZ_SURFACE_LOST`) on that frame; a lost WebGL context is the
  canvas's `webglcontextlost` event, answered with `resetGpu()`. Either way
  the page attaches a fresh canvas: a new device, the pipelines built and the
  station uploaded again. The scene, camera and labels are kept. A WebGPU
  device is otherwise kept across attaches; a WebGL2 device belongs to its
  canvas.
- **View state** (`map.*` results, all targets) also carries
  `azimuth_rad`, `tilt_rad` and `span_m`: where the camera is headed.

Checks:

- `wasm-smoke.sh` drives a map with no surface under Node on each module:
  the builder (its array outside the wasm memory, a package reading meshes
  from the page's array), the frame and label records, pick, view calls,
  gestures, a session's route, a grown memory, and the other backend refused
  as `unsupported_platform`. Then `openMapWithFallback` with both modules and
  their attach stood in for: with a WebGPU adapter only the WebGPU module is
  loaded; a failed WebGPU attach frees that module's map, session, package
  and canvas and draws on the WebGL2 module with the package read again; no
  adapter loads the WebGL2 module alone; an abort frees everything.
- `browser-smoke.sh` opens the synthetic interchange in the dev harness in
  headless Chromium on WebGPU and on WebGL2 (SwiftShader for both), in
  Firefox on WebGL2 (required; `--skip-firefox` skips it and says so
  loudly), and in Chromium on WebGPU with the machine's own GPU when it has
  one (skipped loudly when not; `--require-hardware` makes that a failure).
  Every run chooses its backend itself: Chromium on WebGL2 is Chromium as it
  ships on Linux, with `navigator.gpu` but no adapter, and Firefox headless
  has no `navigator.gpu`.
  It checks the wasm-pack version first (0.13). Each run checks the backend
  chosen, that the page fetched that backend's module and no other, the
  first frame, the label records against the DOM and a pick,
  then compares every pixel of two views with the native
  `knz_render_synthetic` references, rendered for the run: the plan
  (`plan_2d_plain.png`) and the 3D view with the storeys above as a ghost and
  the route x-ray (`ghost_1f_route_plain.png`; `_encoded.png` for a canvas
  whose sRGB view is not honoured; a hardware adapter must match the
  linear one). Pass: no interior pixel (where the reference's 3 × 3
  neighbourhood is flat) more than 3 levels off on a real GPU (hardware
  WebGPU, Firefox WebGL2), at most 1 in 1 000 on SwiftShader, and 90 % of
  edge pixels within 24. Then, with the frame loop idle, it loses the device
  (`GPUDevice.destroy()`) or the context (`WEBGL_lose_context`) and compares
  again after the page has recovered on its own. In Chromium it also checks
  that a WebGPU validation error during attach falls back at run time: the
  WebGL2 module is fetched, the package reopened on it, one canvas left, the
  WebGPU device destroyed, and the plan matching the native pixels; that a WebGPU
  attach superseded before its validation errors arrive still drops the
  device (the next attach fails rather than drawing nothing), that one
  superseded while the browser refuses it a device resolves cancelled
  rather than rejecting, that of two
  overlapping attaches the newer one draws and the older one's device is
  destroyed, that a second file opened during an attach leaves one canvas,
  that a second package's labels never show the first one's text, and that a
  change of pixel ratio alone resizes the canvas. `--dump DIR` writes what
  each canvas showed. Playwright is not a repo dependency:
  `(cd crates/knz-ffi/web && npm i --no-save playwright && npx playwright install chromium firefox)`,
  or `PLAYWRIGHT_MODULE=/dir/with/node_modules`.
- `wasm-size-gate.sh`: the `.wasm` as `wasm-pack --release` writes it (after
  `wasm-opt`), brotli quality 11, raw and compressed. Budgets (ADR-01,
  amended for the split): core module (`wasm`) at most 400 000 bytes, WebGPU
  map module (`web-gpu`) at most 650 000, WebGL2 map module (`web-gl`) at
  most 1 100 000; 334 335, 508 642 and 970 605 bytes now. The one module with
  both backends it replaces was 966 848 bytes, all of it fetched by every
  browser. wasm32 already builds with `panic = "abort"`.

### Dev harness (`crates/knz-ffi/web/`)

A plain HTML and JavaScript page, no framework and no bundler: open a
`.knznav` with the file picker or by dropping it on the page, then pan
(one finger, or drag), zoom (pinch, or the wheel), twist (two fingers),
tilt (two fingers sliding up or down together, or shift-drag), switch floors
and 2D / 3D, and tap a label or a room to pick it. Labels are DOM elements
placed from the label records. The stats panel shows the time to load the
wasm (init), read the package (open), decode the scene (map), open the GPU
and upload the station (gpu) and draw the first frame, the backend chosen
and why, frame times and wasm memory (which the archive is not part of: it
stays in a JavaScript array). The page reads the picked file in the
browser and uploads nothing. Query parameters: `backend=webgpu|webgl2`
(only that one, and only its module), `verify=full|index|none`, `lang=ja|en`,
`motion=reduced`.

On a phone, on the same Wi-Fi network as this machine:

```sh
crates/knz-ffi/web/serve.sh          # builds, then serves https://<LAN address>:8443/
crates/knz-ffi/web/serve.sh --http   # http://<LAN address>:8080/: WebGL2 only on the phone
```

`serve.sh` prints the addresses to open. It listens on localhost and on this
machine's LAN address only, not on every interface (`--host ADDRESS`
replaces the LAN address), and serves nothing but the harness: the page,
its two scripts and the modules in `pkg-webgpu/` and `pkg-webgl2/`, with no
directory listings and no symlinks followed out of `web/` (a `pkg-*/`
linked from elsewhere stops it at startup). Each connection's TLS handshake runs in its own thread, so an idle
client blocks nothing else. Browsers offer WebGPU only to a
secure context, so it serves HTTPS with a self-signed certificate, made once
with `openssl` and kept in `~/.cache/knz-web-harness/`, not in the repo.
Accept the warning once per device: on iPhone Safari, *Show Details* then
*visit this website*; on Android Chrome, *Advanced* then *Proceed*. With USB
debugging an Android phone can skip the certificate: run
`serve.sh --http`, then `adb reverse tcp:8080 tcp:8080`, and open
`http://localhost:8080/` on the phone (localhost is a secure context). If
the phone cannot connect, allow the port through this machine's firewall.
Then tap *Open .knznav* and pick the file from the phone's storage.

Not verified yet: Safari (macOS or iOS) and real phones. Everything above was
run in headless Chromium and Firefox on Linux: software rasterisers, and
Chromium's WebGPU on one desktop GPU (AMD RDNA3, Vulkan).

## Renderer design notes

- **Visibility is index ranges, not shader branches.** Circulation is cut
  into per-storey bands when it is decoded (v1.0 / v1.1 baked meshes) or
  built (v1.2 `circulation_spec.json`). Cutting the building at a floor
  drops the bands above it, so a multi-stop elevator keeps its lower
  segments and a connector rising out of view disappears.
- **A ghosted floor is one layer.** Its geometry is drawn to depth first,
  then blended where depth is equal, so overlapping walls do not stack.
- **The ribbon is drawn twice.** Where it is hidden (`Greater`) as a faint
  tint, then where it is in view (`LessEqual`, biased towards the camera)
  with its casing and travelling chevrons. Above the cutaway plane it is
  not built at all.
- **Route ends are pins in the ribbon mesh.** A green puck stands on the
  origin and a red one on the destination, in the same two draws as the
  ribbon (`|across| >= 2` marks a pin vertex, its sign the end). An end on
  a cut-away storey, or on another storey than the plan's, gets no pin.
- **Labels know about the slab above them.** Every storey carries a plan
  bitmap of its opaque geometry, atria and wells left open. A POI anchor
  whose sight line crosses a solid cell of a storey that is on show comes
  back `occluded` rather than `visible`; cut-away and ghosted storeys hide
  nothing, and floor tags are exempt.
- **Normals cross a transform through its cofactor matrix.**
  `KHR_mesh_quantization` nodes scale each axis differently and explode
  stretches circulation; `Mat4::normal_matrix` is the inverse-transpose
  built from cross products, so there is no division by a flattened axis,
  and the shaders re-normalise.
- **Props are one draw call per catalog id**, placed by a per-instance
  vertex buffer; explode lifts them in the vertex shader.
- **WebGL2 is the floor, not a port.** Uniform buffers only, per-draw data
  through one dynamic-offset block, index-only index buffers. Every indexed
  draw goes through one helper that passes base vertex `0` and first
  instance `0`: a chunk or an instance run is bound as a byte-offset slice
  of its buffer instead. The device is created with
  `Limits::downlevel_webgl2_defaults()` on every backend.
- **Picking is a CPU BVH** over unit footprints; hidden and ghosted floors
  are skipped, and no GPU readback is involved.
- **Compressed meshes decode in Rust.** `knz_scene::meshopt` reads
  `EXT_meshopt_compression` buffer views (`ATTRIBUTES`, `TRIANGLES` and
  `INDICES` modes, `OCTAHEDRAL` / `QUATERNION` / `EXPONENTIAL` filters) with
  every read bounds-checked and the inflated size capped per view and per
  GLB, so a hostile stream is a `SceneError::Glb`, never a panic or an
  unbounded allocation. Its tests replay streams from the reference encoder.
- **No `unsafe`.** Both crates are `#![forbid(unsafe_code)]`; GPU byte views
  of the vertex structs go through `bytemuck`, and a surface arrives from
  the embedder already made.
- **Not implemented:** Draco and `KHR_meshopt_compression` are refused with
  a typed `SceneError::UnsupportedExtension`; label text is the platform's
  to draw from the projected anchors.

## Positioning replay benchmark

`knz_pos_bench` walks deterministic multi-storey routes as sensor streams
(PDR with noise, a barometer with sensor noise, ambient drift and a train-piston
wave every few seconds, elevator and escalator rides) and reports tick latency
(p50 / p95 / max against the 5 ms budget), false floor jumps, missed storey
changes, floor-lock accuracy and position RMSE. It exits non-zero unless every
package keeps tick p95 under budget with zero false floor jumps **and** zero
missed storey changes (`false == 0`, `missed == 0`). It always measures two synthetic
stations; each `.knznav` argument adds a package, read-only, labelled
`Pkg-S` / `Pkg-M` / `Pkg-L` by size unless you give `LABEL=path`.

```sh
cargo run --release -p knz-position --features sim --example knz_pos_bench -- [--runs 8] [--train-every-ms 9000] /path/a.knznav ...
```
