// Browser glue for the wasm map (`KnzMap`, `KnzPackageBuilder`): the backend
// choice, reading a package in chunks, and the frame records in wasm memory.
// Plain ES module, no dependencies. Used by the dev harness and the smoke test.

/** `KnzFrameOut`: 72 bytes, little-endian. Offsets as in `include/knz_ffi.h`. */
export const FRAME_BYTES = 72;
/** `KnzLabelAnchor`: 20 bytes, little-endian. */
export const LABEL_BYTES = 20;

export const SURFACE = { PRESENTED: 0, SKIPPED: 1, LOST: 2 };
export const PACING = { IDLE: 0, SLOW: 1, FULL: 2 };
export const LABEL_SELECTED = 1 << 0;
export const LABEL_FLOOR_TAG = 1 << 1;

/**
 * WebGPU when the browser hands out an adapter, WebGL2 otherwise. The
 * presence of `navigator.gpu` is not enough: it exists on browsers and
 * devices that then have no adapter to give.
 */
export async function webgpuAvailable() {
  if (!globalThis.isSecureContext || !navigator.gpu) return false;
  try {
    return (await navigator.gpu.requestAdapter()) !== null;
  } catch {
    return false;
  }
}

/**
 * Attaches `map` with the first backend that works, each try on a fresh
 * canvas from `makeCanvas()`: a canvas that once had a WebGPU context
 * cannot get a WebGL2 one. `only` restricts the order to one backend.
 * Resolves to `{ backend, canvas, describe, tried }`; rejects with every
 * backend's error when none worked. When a later `attach`, `detach`,
 * `resetGpu` or `free()` superseded this one, resolves to
 * `{ cancelled: true, tried }` with its canvas removed: nothing to do.
 */
export async function attachBest(map, makeCanvas, { only } = {}) {
  const compiled = map.constructor.compiledBackends();
  const order = (only ? [only] : ["webgpu", "webgl2"]).filter((b) => compiled.includes(b));
  const tried = [];
  for (const backend of order) {
    if (backend === "webgpu" && !(await webgpuAvailable())) {
      tried.push({ backend, error: "no WebGPU adapter" });
      continue;
    }
    const canvas = makeCanvas();
    try {
      const describe = JSON.parse(await map.attach(canvas, backend));
      if (describe.cancelled) {
        canvas.remove();
        return { cancelled: true, tried };
      }
      return { backend, canvas, describe, tried };
    } catch (error) {
      tried.push({ backend, error: String(error?.message ?? error) });
      canvas.remove();
    }
  }
  throw new Error(`no backend could draw: ${tried.map((t) => `${t.backend}: ${t.error}`).join("; ") || "none compiled"}`);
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
