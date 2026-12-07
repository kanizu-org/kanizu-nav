// Browser glue for the wasm map (`KnzMap`, `KnzPackageBuilder`): choosing a
// backend and loading only its module, opening a package on it with a runtime
// fallback from WebGPU to WebGL2, reading a package in chunks, and the frame
// records in wasm memory. Plain ES module, no dependencies, nothing global:
// the dev harness, the smoke tests and an app import the same functions.
//
// The map ships as two wasm modules, one per backend: `web-gpu` and `web-gl`
// builds of `knz-ffi` (`web/build.sh`). A browser that draws with WebGPU
// never fetches the WebGL2 one. Where they come from is the caller's: a
// `modules` object, `{ webgpu, webgl2 }`, each a function that resolves to
// that build's wasm-bindgen glue, initialised.
//
//   const modules = {
//     webgpu: webModule(new URL("./pkg-webgpu/knz_ffi.js", import.meta.url).href),
//     webgl2: webModule(new URL("./pkg-webgl2/knz_ffi.js", import.meta.url).href),
//   };
//   // or, for a bundler: webgpu: () => import("./pkg-webgpu/knz_ffi.js").then(initialised)
//   const opened = await openMapWithFallback({ modules, blob: file, makeCanvas, create });

/** `KnzFrameOut`: 96 bytes, little-endian. Offsets as in `include/knz_ffi.h`. */
export const FRAME_BYTES = 96;
/** `KnzLabelAnchor`: 20 bytes, little-endian. */
export const LABEL_BYTES = 20;

export const SURFACE = { PRESENTED: 0, SKIPPED: 1, LOST: 2 };
export const PACING = { IDLE: 0, SLOW: 1, FULL: 2 };
export const LOAD_STAGE = { STAGE_0_ACTIVE_2D: 0, STAGE_1_PLANS: 1, STAGE_2_MESHES: 2, COMPLETE: 3 };
/** `KnzFrameOut.pip_flags` (ABI 5). */
export const PIP_ACTIVE = 1 << 0;
export const PIP_READY = 1 << 1;
export const PIP_ELEVATOR = 1 << 2;
export const PIP_CACHED_HIT = 1 << 3;
export const PIP_NONE = 0xffffffff;
export const LABEL_SELECTED = 1 << 0;
export const LABEL_FLOOR_TAG = 1 << 1;
/** A host marker (`map.set_markers`): `id` is the marker's id, `tier` its class (`MARKER`). ABI 3+. */
export const LABEL_MARKER = 1 << 2;

/**
 * 4-level degradation cascade (flags bits 3-4).
 * Note: `DEGRADE.*` are post-shift values (`(flags & LABEL_DEGRADE_MASK) >> LABEL_DEGRADE_SHIFT`),
 * unlike the pre-shifted C macros `KNZ_LABEL_DEGRADE_*` in `knz_ffi.h`.
 */
export const LABEL_DEGRADE_MASK = 0x18;
export const LABEL_DEGRADE_SHIFT = 3;
export const DEGRADE = { FULL: 0, NAME: 1, ICON: 2, DOT: 3 };
/** Smooth fade-out when leaving viewport/zoom band. */
export const LABEL_LEAVING = 1 << 5;
/** Floor-tag ring on route floors. */
export const LABEL_ROUTE_FLOOR = 1 << 6;
/**
 * 4 sticky sides (tier bits 6-7); lower 6 bits (`LABEL_TIER_MASK`) hold tier 0-2 or marker class 0-4.
 * Note: `SIDE.*` are post-shift values (`(tier & LABEL_SIDE_MASK) >> LABEL_SIDE_SHIFT`),
 * unlike the pre-shifted C macros `KNZ_LABEL_SIDE_*` in `knz_ffi.h`.
 */
export const LABEL_TIER_MASK = 0x3F;
export const LABEL_SIDE_MASK = 0xC0;
export const LABEL_SIDE_SHIFT = 6;
export const SIDE = { RIGHT: 0, LEFT: 1, TOP: 2, BOTTOM: 3 };

/** `KnzPositionAnchor.flags` bits (`KNZ_POSITION_*` in `include/knz_ffi.h`). */
export const POS_PRESENT = 1 << 0;
export const POS_FLOOR_SHOWN = 1 << 1;
export const POS_HAS_HEADING = 1 << 2;
export const POS_FLOOR_LOCKED = 1 << 3;
export const POS_ON_SCREEN = 1 << 4;
export const POS_STALE = 1 << 5;

/** `KNZ_MARKER_*`: the class a marker record carries in its `tier` byte. */
export const MARKER = { DESIGNATED_POINT: 0, TRANSITION_NEXT: 1, TRANSITION_BACK: 2, RESULT_PIN: 3, SAVED_SPOT: 4 };
/** The ABI these offsets and flags are for; compare with the module's `knz_abi_version()`. */
export const ABI_VERSION = 5;

/** The backends, in the order they are tried. */
export const BACKENDS = ["webgpu", "webgl2"];

/**
 * Whether the browser hands out a WebGPU adapter. The presence of
 * `navigator.gpu` is not enough: it exists on browsers and devices that
 * then have no adapter to give.
 */
export async function webgpuAvailable() {
  if (!globalThis.isSecureContext || !globalThis.navigator?.gpu) return false;
  try {
    return (await navigator.gpu.requestAdapter()) !== null;
  } catch {
    return false;
  }
}

/**
 * The backends to try, in order: `[only]` when given; otherwise WebGPU then
 * WebGL2 when the browser hands out a WebGPU adapter, and WebGL2 alone when
 * it does not.
 */
export async function backendOrder({ only } = {}) {
  if (only !== undefined && !BACKENDS.includes(only)) throw new Error(`unknown backend ${JSON.stringify(only)} (${BACKENDS.join(", ")})`);
  if (only) return [only];
  return (await webgpuAvailable()) ? BACKENDS : ["webgl2"];
}

/** Initialises wasm-pack's `--target web` glue (its default export) and returns it. Idempotent. */
export async function initialised(glue) {
  await glue.default();
  return glue;
}

/** A `modules` entry for the `--target web` glue at `url` (its `knz_ffi.js`), loaded when first asked for. */
export function webModule(url) {
  return async () => initialised(await import(url));
}

/** Each `modules` object's loaded modules, by backend: each module is fetched and initialised once. */
const loaded = new WeakMap();

/**
 * The module for `backend`, loaded: `{ backend, glue, memory }`, `glue` the
 * wasm-bindgen exports (`KnzMap`, `KnzPackageBuilder`, …) and `memory` its
 * `WebAssembly.Memory`, where the frame records live. Loads it on the first
 * call for `modules` and `backend`; a load that failed is tried again on the
 * next call. Rejects when the module does not draw with `backend`.
 */
export function loadModule(modules, backend) {
  let cache = loaded.get(modules);
  if (!cache) loaded.set(modules, (cache = new Map()));
  if (!cache.has(backend)) {
    const load = (async () => {
      if (typeof modules[backend] !== "function") throw new Error(`no module for ${backend}`);
      const glue = await modules[backend]();
      const compiled = glue.KnzMap.compiledBackends();
      if (!compiled.includes(backend)) throw new Error(`the ${backend} module draws with ${compiled.join(", ") || "nothing"}`);
      return { backend, glue, memory: glue.knzMemory() };
    })();
    cache.set(backend, load);
    load.catch(() => cache.get(backend) === load && cache.delete(backend));
  }
  return cache.get(backend);
}

/** The module of the first backend `backendOrder({ only })` names, loaded: what an open is most likely to draw with. */
export async function loadMapModule(modules, { only } = {}) {
  return loadModule(modules, (await backendOrder({ only }))[0]);
}

/**
 * Attaches `map` with `backend` on a fresh canvas from `makeCanvas()` (a
 * canvas that once had a WebGPU context cannot get a WebGL2 one). Resolves
 * to `{ canvas, describe }`, or to `{ cancelled: true }` when a later
 * `attach`, `detach`, `resetGpu` or `free()` superseded this one; rejects
 * with the attach's error. The canvas is removed unless attached.
 */
export async function attachFresh(map, backend, makeCanvas) {
  const canvas = makeCanvas();
  let describe;
  try {
    describe = JSON.parse(await map.attach(canvas, backend));
  } catch (error) {
    canvas.remove();
    throw error;
  }
  if (describe.cancelled) {
    canvas.remove();
    return { cancelled: true };
  }
  return { canvas, describe };
}

/**
 * Opens `blob` (a `File` or any Blob) as a map drawing to a fresh canvas, on
 * the first backend of `backendOrder({ only })` that can draw it. Only the
 * modules tried are fetched: with a WebGPU adapter that works, the WebGL2
 * module is never asked for.
 *
 * On each backend: load its module, read the package into it, `create(module,
 * pkg)` the map, attach it. `create` returns `{ map, free }`: the map, set up
 * to draw (`setViewport` before the attach) with whatever goes with it (a
 * session), and `free()` letting go of all of it but the package, the map
 * first. When the attach fails (a device that rejects the pipelines, a canvas
 * that cannot be used), the open frees what it made on that module, the
 * package included, and tries the next backend: the package is read again
 * from `blob` into the next module. A package that does not open fails the
 * whole open; it is not the backend's fault.
 *
 * Resolves to `{ backend, module, pkg, made, map, canvas, describe, tried,
 * timings }`: the caller owns `pkg` and `made` from then on. `tried` lists
 * each backend that failed and why (`{ backend, error }`); `timings`, in ms,
 * are those of the backend that drew: `moduleMs` (0 once loaded), `openMs`
 * (reading the package), `mapMs` (`create`) and `gpuMs` (the attach).
 *
 * `signal` (an `AbortSignal`) abandons it: what it made is freed, which
 * supersedes an attach in flight, its canvas is removed, and it resolves to
 * `{ cancelled: true, tried }`. Rejects with every backend's error when
 * none could draw, everything freed. `onStage(stage, backend)` reports
 * progress: "module", "package", "map", "gpu"; `onProgress(bytes)` the
 * package read.
 */
export async function openMapWithFallback({ modules, blob, makeCanvas, create, only, verify = "full", signal, onStage = () => {}, onProgress = () => {} }) {
  const tried = [];
  const cancelled = () => ({ cancelled: true, tried });
  const order = await backendOrder({ only });
  for (const backend of order) {
    if (signal?.aborted) return cancelled();
    if (only === "webgpu" && !(await webgpuAvailable())) {
      tried.push({ backend, error: "no WebGPU adapter" });
      continue;
    }
    const timings = {};
    let start = performance.now();
    let module;
    try {
      onStage("module", backend);
      module = await loadModule(modules, backend);
    } catch (error) {
      tried.push({ backend, error: `the module did not load: ${error?.message ?? error}` });
      continue;
    }
    timings.moduleMs = performance.now() - start;
    if (signal?.aborted) return cancelled();

    onStage("package", backend);
    start = performance.now();
    const pkg = await openPackage(module.glue, blob, verify, onProgress);
    timings.openMs = performance.now() - start;
    if (signal?.aborted) {
      pkg.free();
      return cancelled();
    }

    onStage("map", backend);
    start = performance.now();
    let made;
    try {
      made = create(module, pkg);
    } catch (error) {
      pkg.free();
      throw error;
    }
    timings.mapMs = performance.now() - start;
    let freed = false;
    const release = () => {
      if (freed) return;
      freed = true;
      made.free();
      pkg.free();
    };
    // Freeing the map supersedes its attach, which then resolves cancelled.
    signal?.addEventListener("abort", release, { once: true });

    onStage("gpu", backend);
    start = performance.now();
    try {
      const attached = await attachFresh(made.map, backend, makeCanvas);
      timings.gpuMs = performance.now() - start;
      if (attached.cancelled || signal?.aborted) {
        attached.canvas?.remove();
        release();
        return cancelled();
      }
      return { backend, module, pkg, made, map: made.map, canvas: attached.canvas, describe: attached.describe, tried, timings };
    } catch (error) {
      release();
      if (signal?.aborted) return cancelled();
      tried.push({ backend, error: String(error?.message ?? error) });
    } finally {
      signal?.removeEventListener("abort", release);
    }
  }
  throw new Error(`no backend could draw: ${tried.map((t) => `${t.backend}: ${t.error}`).join("; ") || "none to try"}`);
}

/**
 * Copies a `File` (or any Blob) into a `KnzPackageBuilder` chunk by chunk:
 * the archive exists once, in a JavaScript `Uint8Array` the package keeps.
 * The wasm memory only ever holds the entry being read (a mesh while the map
 * decodes it), not the archive. `onProgress(bytes)` after each chunk.
 */
export async function openPackage(wasm, blob, verify = "full", onProgress = () => {}) {
  const builder = new wasm.KnzPackageBuilder(blob.size);
  try {
    const reader = blob.stream().getReader();
    for (;;) {
      const { done, value } = await reader.read();
      if (done) break;
      builder.append(value);
      onProgress(builder.filled());
    }
    return builder.finish(verify);
  } finally {
    builder.free();
  }
}

/**
 * Reads the records `renderFrame` wrote. The views are re-created whenever
 * `memory.buffer` is a new object: a grown wasm memory detaches the old one.
 * They are invalid once the map is freed (`map.free()`): its records are
 * gone and the memory will be reused. Make a new reader for a new map.
 */
export class FrameReader {
  constructor(memory, map) {
    this.memory = memory;
    this.map = map;
    this.buffer = null;
  }

  views() {
    if (this.buffer !== this.memory.buffer) {
      this.buffer = this.memory.buffer;
      this.frame = new DataView(this.buffer, this.map.framePtr(), FRAME_BYTES);
      this.labels = new DataView(this.buffer, this.map.labelsPtr(), this.map.labelCapacity() * LABEL_BYTES);
    }
    return this;
  }

  /** The `KnzFrameOut` of the last frame. */
  frameOut() {
    const f = this.views().frame;
    const p = 32;
    return {
      pacing: f.getUint8(4),
      activeFloor: f.getUint8(5),
      viewMode: f.getUint8(6),
      surfaceStatus: f.getUint8(7),
      visibleLabels: f.getUint32(8, true),
      labelsTotal: f.getUint32(12, true),
      packageGeneration: f.getBigUint64(16, true),
      overlayRevision: f.getBigUint64(24, true),
      position: {
        flags: f.getUint8(p + 4),
        tier: f.getUint8(p + 5),
        floor: f.getUint8(p + 6),
        x: f.getFloat32(p + 8, true),
        y: f.getFloat32(p + 12, true),
        accuracyRadius: f.getFloat32(p + 16, true),
        heading: f.getFloat32(p + 20, true),
        accuracyM: f.getFloat32(p + 24, true),
        seq: f.getBigUint64(p + 32, true),
      },
      loadStage: f.getUint8(72),
      activeFloor3d: f.getUint8(73) !== 0,
      readyFloorsCount: f.getUint8(74),
      totalFloorsCount: f.getUint8(75),
      floors3dMask: f.getUint32(76, true),
      floorsPlanMask: f.getUint32(80, true),
      loadI: f.getFloat32(84, true),
      pipFlags: f.getUint32(88, true),
      pipTransitionIndex: f.getUint32(92, true),
    };
  }

  /** Calls `visit(labelId, x, y, tier, flags, depth)` for each of the first `count` label records. */
  eachLabel(count, visit) {
    const l = this.views().labels;
    for (let i = 0; i < count; i++) {
      const o = i * LABEL_BYTES;
      visit(l.getUint32(o + 4, true), l.getFloat32(o + 8, true), l.getFloat32(o + 12, true), l.getUint8(o + 2), l.getUint8(o + 3), l.getFloat32(o + 16, true));
    }
  }
}

/** Smoothly resets the camera bearing to north-up (0 in 2D, AZIMUTH_3D in 3D). */
export function resetNorth(map) {
  return JSON.parse(map.call("map.reset_north", ""));
}
