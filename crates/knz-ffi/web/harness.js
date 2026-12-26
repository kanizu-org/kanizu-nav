// Dev harness for the wasm map. Opens a .knznav from the file picker or a drop,
// draws it with WebGPU (WebGL2 as the fallback), puts the label records on
// screen as DOM, and prints where the time went. The file never leaves the page.
// Each backend is its own wasm module: only the one drawing is fetched, the
// WebGL2 one only when WebGPU has no adapter or its attach fails.
//
// Query parameters: backend=webgpu|webgl2 (only that one), verify=full|index|none,
// lang=ja|en (label names), motion=reduced (no easing, and the route's chevrons
// stand still from the first frame, as in the native reference shots).

import { attachFresh, loadMapModule, openMapWithFallback, webModule, FrameReader, SURFACE, PACING, LABEL_FLOOR_TAG, LABEL_SELECTED, LABEL_TIER_MASK } from "./knz-web.js";

const modules = {
  webgpu: webModule(new URL("./pkg-webgpu/knz_ffi.js", import.meta.url).href),
  webgl2: webModule(new URL("./pkg-webgl2/knz_ffi.js", import.meta.url).href),
};

const params = new URLSearchParams(location.search);
const only = params.get("backend") || undefined;
const verify = params.get("verify") || "full";
const lang = params.get("lang") || (navigator.language.startsWith("ja") ? "ja" : "en");
const reducedMotion = params.get("motion") === "reduced";

const $ = (id) => document.getElementById(id);
const stage = $("stage");
const labelLayer = $("labels");
const status = (text) => ($("status").textContent = text);
const ms = (t) => `${t.toFixed(1)} ms`;
const mib = (bytes) => `${(bytes / 1048576).toFixed(1)} MiB`;

const harness = {
  /** The loaded module the map draws with (`{ backend, glue, memory }`; see `knz-web.js`). */
  module: null,
  memory: null,
  map: null,
  pkg: null,
  /** The map mirrors this session: plan a route with `session.call("route.plan", …)`. */
  session: null,
  canvas: null,
  backend: null,
  gpu: null,
  timings: {},
  /** Resolves with `timings` after the first frame of each package opened. */
  ready: null,
  errors: [],
};
window.knzHarness = harness;
harness.wake = () => wake();

// ---- frame loop ----------------------------------------------------------

let reader = null;
let catalog = [];
let running = false;
let lastTime = 0;
let recovering = false;
let buildFailed = false;
const cpu = [];
const intervals = [];
const push = (list, value) => {
  list.push(value);
  if (list.length > 240) list.shift();
};
const percentile = (list, p) => {
  if (!list.length) return NaN;
  const sorted = [...list].sort((a, b) => a - b);
  return sorted[Math.min(sorted.length - 1, Math.floor((p / 100) * sorted.length))];
};

/** Runs the loop until the map says nothing moves. Input calls this again. */
function wake() {
  if (running || !harness.map) return;
  running = true;
  lastTime = performance.now();
  requestAnimationFrame(tick);
}

function tick(now) {
  if (!harness.map) return (running = false);
  const dt = Math.min(0.1, Math.max(0, (now - lastTime) / 1000));
  push(intervals, now - lastTime);
  lastTime = now;
  const out = renderOnce(dt);
  if (out.surfaceStatus === SURFACE.LOST) {
    running = false;
    recover("the GPU device was lost");
    return;
  }
  let stage = out.loadStage;
  if (!buildFailed && out.loadStage < 3) {
    stage = harness.map.stepLoad(out.pacing === PACING.FULL ? 2.0 : 4.0);
    const buildError = harness.map.takeBuildError?.();
    if (buildError) {
      buildFailed = true;
      harness.errors.push(buildError);
      console.error("Map build error:", buildError);
      status(`map build failed: ${buildError}`);
      running = false;
      return;
    }
  }
  if (out.pacing === PACING.IDLE && (buildFailed || stage >= 3)) {
    running = false;
    return;
  }
  requestAnimationFrame(tick);
}

/** One `renderFrame`, its labels placed, its cost recorded. */
function renderOnce(dt) {
  const start = performance.now();
  const shown = harness.map.renderFrame(dt);
  push(cpu, performance.now() - start);
  const out = reader.frameOut();
  placeLabels(shown);
  const gpuError = harness.map.takeGpuError();
  if (gpuError) {
    harness.errors.push(gpuError);
    console.error("GPU error:", gpuError);
  }
  if (out.activeFloor !== activeFloor) showFloor(out.activeFloor);
  if (out.viewMode !== viewMode) showMode(out.viewMode);
  return out;
}

// ---- labels as DOM ---------------------------------------------------------

const pool = [];
function placeLabels(count) {
  let used = 0;
  reader.eachLabel(count, (id, x, y, tier, flags) => {
    const entry = catalog[id];
    if (!entry) return;
    let el = pool[used];
    if (!el) {
      el = document.createElement("div");
      labelLayer.appendChild(el);
      pool.push(el);
    }
    used++;
    if (el.dataset.id !== String(id)) {
      el.dataset.id = id;
      el.textContent = entry.text;
    }
    el.className = `label t${tier & LABEL_TIER_MASK}${flags & LABEL_FLOOR_TAG ? " floor" : ""}${flags & LABEL_SELECTED ? " selected" : ""}`;
    el.style.transform = `translate(${x.toFixed(1)}px, ${y.toFixed(1)}px) translate(-50%, -50%)`;
    el.hidden = false;
  });
  for (let i = used; i < pool.length; i++) pool[i].hidden = true;
}

function nameOf(entry) {
  const n = entry.name;
  if (n && typeof n === "object") return n[lang] || n.ja || n.en || entry.poi_id || "";
  return n || entry.poi_id || entry.level_id || "";
}

// ---- floors and mode -------------------------------------------------------

let activeFloor = -1;
let viewMode = -1;
function buildFloors() {
  const floors = new Map();
  for (const entry of catalog) if (entry.kind === "floor") floors.set(entry.floor, entry.text || entry.level_id);
  const box = $("floors");
  box.replaceChildren();
  for (const floor of [...floors.keys()].sort((a, b) => b - a)) {
    const button = document.createElement("button");
    button.textContent = floors.get(floor);
    button.dataset.floor = floor;
    button.onclick = () => call("map.set_floor", { floor });
    box.appendChild(button);
  }
  box.hidden = floors.size === 0;
  activeFloor = -1;
}
function showFloor(floor) {
  activeFloor = floor;
  for (const button of $("floors").children) button.setAttribute("aria-pressed", String(Number(button.dataset.floor) === floor));
}
function showMode(mode) {
  viewMode = mode;
  $("mode").textContent = mode === 0 ? "3D" : "2D";
}
$("mode").onclick = () => call("map.set_mode", { mode: viewMode === 0 ? "oblique_3d" : "plan_2d" });
$("frame").onclick = () => call("map.frame_station");

function call(method, payload) {
  if (!harness.map) return null;
  const result = JSON.parse(harness.map.call(method, payload === undefined ? "" : JSON.stringify(payload)));
  wake();
  return result;
}

// ---- gestures --------------------------------------------------------------

const pointers = new Map();
let two = null; // { mode, startCx, startCy, startDist, startAngle, cx, cy, dist, angle }
let tap = null;
const SLOP = 8;
const TILT_PER_PT = 0.006;
const wrap = (a) => Math.atan2(Math.sin(a), Math.cos(a));
const local = (e) => {
  const r = stage.getBoundingClientRect();
  return { x: e.clientX - r.left, y: e.clientY - r.top };
};
const gesture = (cx, cy, dx, dy, zoom, dAz, dTilt) => {
  if (!harness.map) return;
  harness.map.gesture(cx, cy, dx, dy, zoom, dAz, dTilt);
  wake();
};
function twoFingerState() {
  const [a, b] = [...pointers.values()];
  return { cx: (a.x + b.x) / 2, cy: (a.y + b.y) / 2, dist: Math.max(1, Math.hypot(b.x - a.x, b.y - a.y)), angle: Math.atan2(b.y - a.y, b.x - a.x), sideBySide: Math.abs(b.y - a.y) < Math.abs(b.x - a.x) };
}
stage.addEventListener("pointerdown", (e) => {
  stage.setPointerCapture(e.pointerId);
  const p = local(e);
  pointers.set(e.pointerId, { ...p, button: e.button, shift: e.shiftKey });
  tap = pointers.size === 1 ? { ...p, t: performance.now() } : null;
  if (pointers.size === 2) {
    const s = twoFingerState();
    two = { mode: "undecided", startCx: s.cx, startCy: s.cy, startDist: s.dist, startAngle: s.angle, ...s };
  }
});
stage.addEventListener("pointermove", (e) => {
  const prev = pointers.get(e.pointerId);
  if (!prev) return;
  const p = local(e);
  pointers.set(e.pointerId, { ...prev, ...p });
  if (tap && Math.hypot(p.x - tap.x, p.y - tap.y) > SLOP) tap = null;
  if (pointers.size === 1) {
    const dx = p.x - prev.x;
    const dy = p.y - prev.y;
    if (prev.button === 2 || prev.shift) gesture(p.x, p.y, 0, 0, 1, dx * 0.008, -dy * TILT_PER_PT);
    else gesture(p.x, p.y, dx, dy, 1, 0, 0);
  } else if (pointers.size === 2 && two) {
    const s = twoFingerState();
    if (two.mode === "undecided") {
      const dx = s.cx - two.startCx;
      const dy = s.cy - two.startCy;
      const pinched = Math.abs(Math.log(s.dist / two.startDist)) > 0.08;
      const twisted = Math.abs(wrap(s.angle - two.startAngle)) > 0.12;
      if (Math.abs(dy) > SLOP && Math.abs(dy) > 2 * Math.abs(dx) && !pinched && !twisted && s.sideBySide) two.mode = "tilt";
      else if (pinched || twisted || Math.hypot(dx, dy) > SLOP) two.mode = "transform";
    }
    if (two.mode === "transform") {
      gesture(s.cx, s.cy, s.cx - two.cx, s.cy - two.cy, Math.min(2, Math.max(0.5, s.dist / two.dist)), wrap(s.angle - two.angle), 0);
    } else if (two.mode === "tilt") {
      gesture(s.cx, s.cy, 0, 0, 1, 0, -(s.cy - two.cy) * TILT_PER_PT);
    }
    Object.assign(two, s);
  }
});
const lift = (e) => {
  if (!pointers.has(e.pointerId)) return;
  pointers.delete(e.pointerId);
  if (pointers.size < 2) two = null;
  if (tap && e.type === "pointerup" && performance.now() - tap.t < 350 && harness.map) {
    const result = call("map.pick", { x_pt: tap.x, y_pt: tap.y, select: true });
    const hit = result?.hit;
    status(hit ? `picked ${hit.poi_id ?? hit.unit_id ?? "a unit"} on ${hit.level_id}` : "picked nothing");
  }
  tap = null;
};
stage.addEventListener("pointerup", lift);
stage.addEventListener("pointercancel", lift);
stage.addEventListener("contextmenu", (e) => e.preventDefault());
stage.addEventListener(
  "wheel",
  (e) => {
    e.preventDefault();
    const p = local(e);
    gesture(p.x, p.y, 0, 0, Math.exp(-e.deltaY * (e.ctrlKey ? 0.01 : 0.002)), 0, 0);
  },
  { passive: false },
);

// ---- viewport --------------------------------------------------------------

function viewportSize() {
  const dpr = window.devicePixelRatio || 1;
  return { w: Math.max(1, Math.round(stage.clientWidth * dpr)), h: Math.max(1, Math.round(stage.clientHeight * dpr)), dpr };
}
function applyViewport() {
  if (!harness.map) return;
  const { w, h, dpr } = viewportSize();
  if (harness.canvas) [harness.canvas.width, harness.canvas.height] = [w, h];
  harness.map.setViewport(w, h, dpr, 0, 0, 0, 0);
  wake();
}
new ResizeObserver(applyViewport).observe(stage);
// A new pixel ratio alone (browser zoom, a move to another screen) resizes no element: watch for it.
function watchPixelRatio() {
  matchMedia(`(resolution: ${window.devicePixelRatio || 1}dppx)`).addEventListener(
    "change",
    () => {
      applyViewport();
      watchPixelRatio();
    },
    { once: true },
  );
}
watchPixelRatio();
document.addEventListener("visibilitychange", () => {
  if (!harness.map) return;
  harness.map.setSuspended(document.hidden);
  if (!document.hidden) wake();
});

// ---- attaching, and coming back from a lost device ---------------------------

function makeCanvas() {
  const canvas = document.createElement("canvas");
  const { w, h } = viewportSize();
  [canvas.width, canvas.height] = [w, h];
  canvas.addEventListener("webglcontextlost", (e) => {
    e.preventDefault();
    recover("the WebGL context was lost");
  });
  stage.insertBefore(canvas, labelLayer);
  return canvas;
}

/** Attaches a fresh canvas with the backend drawing now. */
async function recover(why) {
  if (recovering || !harness.map) return;
  recovering = true;
  status(`${why}; attaching a fresh canvas…`);
  harness.map.resetGpu();
  harness.canvas?.remove();
  harness.canvas = null;
  try {
    const start = performance.now();
    const result = await attachFresh(harness.map, harness.backend, makeCanvas);
    // Something newer (another file, a reset) took over meanwhile.
    if (result.cancelled) return;
    const took = performance.now() - start;
    harness.canvas = result.canvas;
    harness.gpu = harness.map.gpuDescription();
    harness.timings.recoveries = (harness.timings.recoveries || 0) + 1;
    harness.timings.lastRecoveryMs = took;
    buildFailed = false;
    status(`recovered on ${harness.backend} in ${ms(took)}`);
    wake();
  } catch (error) {
    status(String(error.message ?? error));
  } finally {
    recovering = false;
  }
}

// ---- opening a package -------------------------------------------------------

/** Bumped by every `open`: an open that finds it moved on after an `await` was superseded and stops. */
let opened = 0;
/** Aborts the open in flight: what it made is freed and its attach superseded. */
let opening = null;

const STAGES = { module: "loading the {} module…", package: "reading the package into the {} module…", map: "decoding the scene…", gpu: "opening the GPU ({}), decoding and uploading the station…" };

/** The map, its session and their setup, on `module`: `openMapWithFallback` calls it once per backend it tries. */
function createMap(module, pkg) {
  const session = new module.glue.KnzSession(pkg);
  const map = module.glue.KnzMap.withSession(pkg, session);
  if (reducedMotion) map.call("map.set_reduced_motion", JSON.stringify({ reduced: true }));
  // A device lost while the loop is idle: the next frame reports it, so run one now.
  map.onGpuLost(wake);
  const { w, h, dpr } = viewportSize();
  map.setViewport(w, h, dpr, 0, 0, 0, 0);
  return {
    map,
    session,
    free() {
      map.free();
      session.free();
    },
  };
}

async function open(file) {
  const seq = ++opened;
  const stale = () => seq !== opened;
  let resolveReady, rejectReady;
  harness.ready = new Promise((resolve, reject) => ([resolveReady, rejectReady] = [resolve, reject]));
  harness.ready.catch(() => {});
  try {
    close();
    const controller = (opening = new AbortController());
    $("empty").hidden = true;
    const t = { initMs: harness.timings.initMs, fileBytes: file.size };
    status(`reading ${file.name}…`);
    // A newer open aborts this one: everything it made is freed, and it resolves cancelled.
    const result = await openMapWithFallback({
      modules,
      blob: file,
      only,
      verify,
      signal: controller.signal,
      makeCanvas,
      create: createMap,
      onStage: (stage, backend) => stale() || status(STAGES[stage].replace("{}", backend)),
      onProgress: (n) => stale() || status(`reading ${file.name}: ${mib(n)} of ${mib(file.size)}`),
    });
    if (result.cancelled || stale()) return;
    opening = null;
    Object.assign(harness, {
      module: result.module,
      memory: result.module.memory,
      pkg: result.pkg,
      session: result.made.session,
      map: result.map,
      canvas: result.canvas,
      backend: result.backend,
      gpu: result.map.gpuDescription(),
      fallbacks: result.tried,
    });
    Object.assign(t, result.timings);
    reader = new FrameReader(harness.memory, harness.map);
    catalog = JSON.parse(harness.map.call("map.labels_catalog", "")).labels.map((entry) => ({ ...entry, text: nameOf(entry) }));
    buildFloors();
    applyViewport();

    const start = performance.now();
    const out = renderOnce(0);
    t.firstFrameMs = performance.now() - start;
    t.firstFrameStatus = out.surfaceStatus;
    t.backend = harness.backend;
    t.gpu = harness.gpu;
    t.labels = result.describe.label_count;
    harness.timings = t;
    $("mode").disabled = $("frame").disabled = false;
    status(`${file.name}: ${harness.backend}`);
    wake();
    resolveReady(t);
  } catch (error) {
    if (stale()) return;
    const message = String(error?.message ?? error);
    harness.errors.push(message);
    status(message);
    rejectReady(error);
  }
}

function close() {
  running = false;
  buildFailed = false;
  // Frees whatever an open in flight made, which cancels its attach and lets go of its device.
  opening?.abort();
  opening = null;
  harness.map?.free();
  harness.session?.free();
  harness.pkg?.free();
  // Every canvas, not only the attached one: an attach still pending has put one up too.
  for (const canvas of stage.querySelectorAll("canvas")) canvas.remove();
  Object.assign(harness, { map: null, session: null, pkg: null, canvas: null, backend: null, gpu: null });
  reader = null;
  // Label ids index the closed package's catalog: a pooled element must not keep showing its text.
  for (const el of pool) {
    el.hidden = true;
    delete el.dataset.id;
  }
  $("floors").hidden = true;
  $("mode").disabled = $("frame").disabled = true;
}

$("file").addEventListener("change", (e) => e.target.files[0] && open(e.target.files[0]));
window.addEventListener("dragover", (e) => {
  e.preventDefault();
  document.body.classList.add("dragging");
});
window.addEventListener("dragleave", () => document.body.classList.remove("dragging"));
window.addEventListener("drop", (e) => {
  e.preventDefault();
  document.body.classList.remove("dragging");
  const file = e.dataTransfer?.files?.[0];
  if (file) open(file);
});

// ---- stats -------------------------------------------------------------------

$("toggle-stats").onclick = (e) => {
  const stats = $("stats");
  stats.hidden = !stats.hidden;
  e.target.setAttribute("aria-pressed", String(!stats.hidden));
};
setInterval(() => {
  if ($("stats").hidden) return;
  const t = harness.timings;
  const lines = [
    `init        ${t.initMs !== undefined ? ms(t.initMs) : "…"}${t.moduleMs > 1 ? `  (+ ${ms(t.moduleMs)} for the ${harness.backend} module)` : ""}`,
    `open        ${t.openMs !== undefined ? `${ms(t.openMs)}  (${mib(t.fileBytes)}, verify ${verify})` : "—"}`,
    `map         ${t.mapMs !== undefined ? ms(t.mapMs) : "—"}  (scene decode, meshes let go)`,
    `gpu         ${t.gpuMs !== undefined ? ms(t.gpuMs) : "—"}  (adapter, device, pipelines, mesh decode and upload)`,
    `first frame ${t.firstFrameMs !== undefined ? ms(t.firstFrameMs) : "—"}`,
    `backend     ${harness.backend ?? "—"}${harness.fallbacks?.length ? `  (after ${harness.fallbacks.map((f) => `${f.backend}: ${f.error}`).join("; ")})` : ""}`,
    `adapter     ${harness.gpu ?? "—"}`,
    `frame cpu   p50 ${ms(percentile(cpu, 50))}  p95 ${ms(percentile(cpu, 95))}`,
    `frame gap   p50 ${ms(percentile(intervals, 50))}  p95 ${ms(percentile(intervals, 95))}`,
    `wasm memory ${harness.memory ? mib(harness.memory.buffer.byteLength) : "—"}${t.fileBytes !== undefined ? `  (the ${mib(t.fileBytes)} archive is held in JavaScript)` : ""}`,
    `canvas      ${harness.canvas ? `${harness.canvas.width}×${harness.canvas.height} @${devicePixelRatio}x` : "—"}`,
  ];
  if (t.recoveries) lines.push(`recovered   ${t.recoveries}× (last ${ms(t.lastRecoveryMs)})`);
  if (harness.errors.length) lines.push(`last error  ${harness.errors[harness.errors.length - 1]}`);
  $("stats").textContent = lines.join("\n");
}, 500);

// ---- start -------------------------------------------------------------------

// The module this browser will most likely draw with, loaded now so that opening a file does not wait for it.
const initStart = performance.now();
try {
  harness.module = await loadMapModule(modules, { only });
  harness.memory = harness.module.memory;
  harness.timings.initMs = performance.now() - initStart;
  status(`ready: the ${harness.module.backend} module${globalThis.isSecureContext ? "" : " (not a secure context: no WebGPU)"}`);
} catch (error) {
  status(`wasm failed to load: ${error.message ?? error}`);
  throw error;
}
