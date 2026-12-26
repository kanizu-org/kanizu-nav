// Browser smoke test of the wasm map, driven through the dev harness page.
// Run by `crates/knz-ffi/browser-smoke.sh`, which builds everything it needs:
//
//   node crates/knz-ffi/web/smoke.mjs --package STATION.knznav --references DIR [--size WxH]
//       [--only chromium-webgpu|chromium-webgl2|firefox-webgl2|hardware-webgpu|chromium-attach]
//       [--skip-firefox] [--require-hardware] [--dump DIR]
//
// DIR holds `plan_2d_plain.png`, `ghost_1f_route_plain.png` and
// `ghost_1f_route_plain_encoded.png` from `knz_render_synthetic`. For each browser and backend: open the package
// through the harness's file picker (`KnzPackageBuilder`), check the backend
// that was chosen and that only its wasm module was fetched (a WebGPU page
// never fetches the WebGL2 module), the first frame, the label records and a
// pick, then put the map in the views the native references show and compare
// every pixel; last, lose the device or the WebGL context and check that the
// harness comes back drawing the same pixels, with no frame asked for
// meanwhile. Then, in Chromium: a WebGPU attach that hits a validation error
// frees the WebGPU module's map and package, loads the WebGL2 module, reopens
// the package there and draws; a WebGPU attach superseded before its errors
// arrive still drops its device, and one superseded while the browser refuses
// it a device resolves cancelled, not failed; overlapping attaches leave the newest one
// drawing; a second file opened during an attach leaves one canvas; a second
// package's labels never show the first one's text; a new pixel ratio alone
// resizes the canvas.

import assert from "node:assert/strict";
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";

import { FRAME_BYTES } from "./knz-web.js";

const here = path.dirname(fileURLToPath(import.meta.url));
const argv = process.argv.slice(2);
const flag = (name) => argv.includes(`--${name}`);
const option = (name) => (argv.includes(`--${name}`) ? argv[argv.indexOf(`--${name}`) + 1] : undefined);
const packagePath = option("package");
const referenceDir = option("references");
assert.ok(packagePath && referenceDir, "usage: smoke.mjs --package STATION.knznav --references DIR");
const [WIDTH, HEIGHT] = (option("size") ?? "640x400").split("x").map(Number);
if (option("dump")) fs.mkdirSync(option("dump"), { recursive: true });

// Playwright is not a dependency of the repo: `npm i --no-save playwright` next to this file, or PLAYWRIGHT_MODULE.
const require = createRequire(import.meta.url);
const { chromium, firefox } = require(process.env.PLAYWRIGHT_MODULE ? path.join(process.env.PLAYWRIGHT_MODULE, "node_modules", "playwright") : "playwright");

// SwiftShader for both APIs. Without an ANGLE backend the headless shell has no
// shared-image backing for a WebGPU canvas and destroys the device after a frame.
const CHROMIUM_SWIFTSHADER = ["--enable-unsafe-webgpu", "--use-angle=swiftshader", "--use-webgpu-adapter=swiftshader", "--enable-features=Vulkan"];
// SwiftShader for WebGL2, and WebGPU left as Chromium ships it on Linux: `navigator.gpu` is there, but it hands out no adapter.
const CHROMIUM_NO_WEBGPU = ["--use-angle=swiftshader"];
// The machine's own GPU through Vulkan, when it has one Chromium will use.
const CHROMIUM_HARDWARE = ["--enable-unsafe-webgpu", "--use-angle=vulkan", "--enable-features=Vulkan", "--ignore-gpu-blocklist"];

// ---- a static server for the harness directory --------------------------------

const TYPES = { ".html": "text/html", ".js": "text/javascript", ".wasm": "application/wasm", ".json": "application/json" };
const server = http.createServer((req, res) => {
  const file = path.join(here, decodeURIComponent(new URL(req.url, "http://x").pathname));
  if (!file.startsWith(here) || !fs.existsSync(file) || fs.statSync(file).isDirectory()) {
    res.writeHead(404).end();
    return;
  }
  res.writeHead(200, { "content-type": TYPES[path.extname(file)] ?? "application/octet-stream", "cache-control": "no-store" });
  fs.createReadStream(file).pipe(res);
});
await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
const origin = `http://127.0.0.1:${server.address().port}`;

// ---- pixels ------------------------------------------------------------------------

// `_encoded`: the frame drawn to a linear target with the shaders encoding sRGB,
// as a WebGPU canvas is drawn where its sRGB view is not honoured (SwiftShader).
// Blending and the multisample resolve then work on encoded values, which only
// translucent draws and edges show: the ghost shot has its own reference for it.
const SHOTS = ["plan_2d_plain", "ghost_1f_route_plain", "ghost_1f_route_plain_encoded"];
const references = Object.fromEntries(SHOTS.map((name) => [name, fs.readFileSync(path.join(referenceDir, `${name}.png`)).toString("base64")]));

// Every pixel of the canvas (640 × 400 = 256 000) is compared with the native
// reference, rendered by `knz_render_synthetic` for this run: no expected value
// is written down here. A pixel whose 3 × 3 neighbourhood in the reference is
// flat (no channel varies by more than FLAT_RANGE) is an interior pixel, about
// 80–90 % of the image. Rasterisers agree there; only the colour pipeline (the
// clear colour, sRGB encoding, blending on linear or encoded values) moves a
// whole surface. Edge pixels are where rasterisers legitimately differ
// (coverage, multisample positions, shadow filtering).
//
// Pass: no interior pixel differs by more than INTERIOR_TOLERANCE levels on a
// real GPU (hardware WebGPU, Firefox WebGL2), at most MAX_INTERIOR_OVER of them
// (1 in 1 000, about 200) on SwiftShader, and at least MIN_EDGE_MATCHING of the
// edge pixels are within EDGE_TOLERANCE.
//
// Why: the old rule (164 samples, 90 % within 6 levels) let 16 samples be
// anything. Measured in the ghost shot, interior pixels over 3 levels:
// hardware WebGPU 0, Firefox WebGL2 0, Chromium WebGL2 on SwiftShader 47 and
// SwiftShader WebGPU against its shader-encoded reference 50 (isolated
// one-pixel seams); blending on encoded values instead of linear ones (the
// shaders encoding on a hardware adapter) 1 243, and a wrong sRGB encoding
// moves every one. On a real GPU nothing may differ, so a single wrong pixel
// fails. SwiftShader's budget is 4 times its worst seams and a sixth of the
// smallest pipeline error, and nothing larger than a small patch hides in it.
const FLAT_RANGE = 2;
const INTERIOR_TOLERANCE = 3;
/** Interior pixels over INTERIOR_TOLERANCE allowed, as a share of them: SwiftShader's seams. */
const MAX_INTERIOR_OVER = { swiftshader: 1 / 1000, gpu: 0 };
const EDGE_TOLERANCE = 24;
const MIN_EDGE_MATCHING = 0.9;
/** Interior pixels a reference must have for the check to mean something. */
const MIN_INTERIOR_SHARE = 0.5;

/** In the page: sets up `shot`, draws it settled, and compares it with the reference, in the same task as the frame. */
async function shotPixels(page, shot) {
  return page.evaluate(
    async ({ shot, reference, rule, frameBytes }) => {
      const h = window.knzHarness;
      const call = (method, payload) => JSON.parse(h.map.call(method, payload ? JSON.stringify(payload) : ""));
      const settle = () => {
        for (let i = 0; i < 64 && h.map.stepLoad(16.0) < 3; i++) {}
        for (let i = 0; i < 4; i++) h.map.renderFrame(5);
      };
      call("map.set_reduced_motion", { reduced: true });
      call("map.pick", { x_pt: -1, y_pt: -1, select: true }); // clears any highlight
      call("map.set_mode", { mode: "plan_2d" });
      call("map.set_floor", { level_id: "level-1f" });
      call("map.frame_station");
      settle();
      if (shot.startsWith("ghost_1f_route_plain")) {
        // As the native shot: from the plan to 3D (the default heading), ghost, a route from the entrance to B1, framed.
        call("map.set_mode", { mode: "oblique_3d" });
        call("map.set_cutaway", { mode: "ghost" });
        const plan = JSON.parse(h.session.call("route.plan", JSON.stringify({ from: { node_id: 100 }, to: { node_id: 411 }, profile: "shortest", now_unix_ms: 0 })));
        if (plan.outcome !== "route") throw new Error(`no route: ${JSON.stringify(plan)}`);
        call("map.frame_route");
        settle();
      }
      const status = new DataView(h.memory.buffer, h.map.framePtr(), frameBytes).getUint8(7);
      const { width, height } = h.canvas;
      const read = (source) => {
        const ctx = new OffscreenCanvas(width, height).getContext("2d", { colorSpace: "srgb" });
        ctx.drawImage(source, 0, 0);
        return ctx.getImageData(0, 0, width, height).data;
      };
      const got = read(h.canvas); // same task as the frame: the drawing buffer is still there
      let dump;
      if (rule.dump) {
        const out = new OffscreenCanvas(width, height);
        out.getContext("2d").putImageData(new ImageData(got, width, height), 0, 0);
        const bytes = new Uint8Array(await (await out.convertToBlob({ type: "image/png" })).arrayBuffer());
        dump = btoa(Array.from(bytes, (b) => String.fromCharCode(b)).join(""));
      }
      const png = await createImageBitmap(await (await fetch(`data:image/png;base64,${reference}`)).blob(), { colorSpaceConversion: "none" });
      if (png.width !== width || png.height !== height) return { status, size: [width, height], referenceSize: [png.width, png.height] };
      const want = read(png);
      const at = (x, y) => (y * width + x) * 4;
      const diff = (i) => Math.max(Math.abs(got[i] - want[i]), Math.abs(got[i + 1] - want[i + 1]), Math.abs(got[i + 2] - want[i + 2]));
      const flat = (x, y) => {
        const c = at(x, y);
        for (let dy = -1; dy <= 1; dy++)
          for (let dx = -1; dx <= 1; dx++) {
            const [nx, ny] = [x + dx, y + dy];
            if (nx < 0 || ny < 0 || nx >= width || ny >= height) continue;
            const n = at(nx, ny);
            if (Math.max(Math.abs(want[n] - want[c]), Math.abs(want[n + 1] - want[c + 1]), Math.abs(want[n + 2] - want[c + 2])) > rule.flatRange) return false;
          }
        return true;
      };
      const interior = { count: 0, over: 0, max: 0, worst: [] };
      const edge = { count: 0, within: 0, max: 0 };
      const hist = new Array(8).fill(0); // interior differences 0..6, 7+
      for (let y = 0; y < height; y++)
        for (let x = 0; x < width; x++) {
          const i = at(x, y);
          const d = diff(i);
          if (flat(x, y)) {
            interior.count++;
            hist[Math.min(7, d)]++;
            interior.max = Math.max(interior.max, d);
            if (d > rule.interiorTolerance) {
              interior.over++;
              if (interior.worst.length < 5 || d > interior.worst.at(-1).d) {
                interior.worst.push({ x, y, d, got: [got[i], got[i + 1], got[i + 2]], want: [want[i], want[i + 1], want[i + 2]] });
                interior.worst.sort((a, b) => b.d - a.d).splice(5);
              }
            }
          } else {
            edge.count++;
            edge.max = Math.max(edge.max, d);
            if (d <= rule.edgeTolerance) edge.within++;
          }
        }
      const corner = (x, y) => [...got.slice(at(x, y), at(x, y) + 3)];
      return { status, size: [width, height], referenceSize: [png.width, png.height], interior, edge, hist, backdrop: { got: corner(1, 1), want: [...want.slice(at(1, 1), at(1, 1) + 3)] }, dump };
    },
    { shot, reference: references[shot], rule: { flatRange: FLAT_RANGE, interiorTolerance: INTERIOR_TOLERANCE, edgeTolerance: EDGE_TOLERANCE, dump: Boolean(option("dump")) }, frameBytes: FRAME_BYTES },
  );
}

/**
 * Checks a `shotPixels` result against the rule above, drawn by `rasteriser`
 * ("swiftshader" or "gpu"); returns a one-line summary. With `--dump DIR`,
 * writes what the canvas showed there first.
 */
function comparePixels(label, shot, result, rasteriser) {
  if (result.dump) fs.writeFileSync(path.join(option("dump"), `${label.replaceAll(/[^a-z0-9]+/gi, "-")}-${shot}.png`), Buffer.from(result.dump, "base64"));
  assert.equal(result.status, 0, `${label} ${shot}: the frame was not presented`);
  assert.deepEqual(result.size, [WIDTH, HEIGHT], `${label} ${shot}: canvas size`);
  assert.deepEqual(result.referenceSize, [WIDTH, HEIGHT], `${label} ${shot}: reference size`);
  const { interior, edge, hist, backdrop } = result;
  const total = interior.count + edge.count;
  const edgeMatching = edge.count ? edge.within / edge.count : 1;
  const summary =
    `${shot}: backdrop ${backdrop.got} (native ${backdrop.want}); interior ${interior.count} px (${((100 * interior.count) / total).toFixed(0)}%), ` +
    `max diff ${interior.max}, ${interior.over} over ${INTERIOR_TOLERANCE}, histogram 0..7+ [${hist.join(" ")}]; ` +
    `edges ${edge.count} px, ${(100 * edgeMatching).toFixed(1)}% within ${EDGE_TOLERANCE}, max ${edge.max}`;
  const worst = interior.worst.map((w) => `(${w.x},${w.y}) got ${w.got} want ${w.want}`).join("; ");
  assert.ok(interior.count / total >= MIN_INTERIOR_SHARE, `${label}: too few interior pixels to judge: ${summary}`);
  assert.ok(interior.over <= MAX_INTERIOR_OVER[rasteriser] * interior.count, `${label}: interior pixels differ from the native reference: ${summary}; worst ${worst}`);
  assert.ok(edgeMatching >= MIN_EDGE_MATCHING, `${label}: edges differ from the native reference: ${summary}`);
  return summary;
}

/**
 * Test hooks, installed before the page's scripts: every WebGPU device the
 * page opens (and how it was lost), every canvas configuration, a delay
 * before every device is handed over (`?knz-delay-device=ms`) or only the
 * next one (`__knz.delayNextDeviceMs`), the next device refused
 * (`__knz.failNextDevice`, after that delay), and a validation error inside every
 * render pipeline creation while `__knz.failPipelines` is set
 * (`?knz-test=fail-webgpu-pipelines` sets it from the start), after which
 * `__knz.afterPipeline`, when set, runs once as a microtask: as soon as the
 * attach that made the pipeline awaits its error scopes. Every `matchMedia`
 * query the page makes, in `__knz.mediaQueries`.
 */
function installHooks() {
  const params = new URLSearchParams(location.search);
  const knz = (globalThis.__knz = {
    devices: [],
    requested: 0,
    configures: [],
    mediaQueries: [],
    delayDeviceMs: Number(params.get("knz-delay-device") ?? 0),
    delayNextDeviceMs: 0,
    failNextDevice: false,
    failPipelines: params.get("knz-test") === "fail-webgpu-pipelines",
  });
  const matchMedia = window.matchMedia.bind(window);
  window.matchMedia = (query) => {
    const list = matchMedia(query);
    knz.mediaQueries.push(list);
    return list;
  };
  if (!globalThis.GPUAdapter) return;
  const requestDevice = GPUAdapter.prototype.requestDevice;
  GPUAdapter.prototype.requestDevice = async function (descriptor) {
    knz.requested++;
    const [delay, fail] = [knz.delayNextDeviceMs || knz.delayDeviceMs, knz.failNextDevice];
    [knz.delayNextDeviceMs, knz.failNextDevice] = [0, false];
    if (fail) {
      if (delay) await new Promise((resolve) => setTimeout(resolve, delay));
      throw new DOMException("knz test: no device", "OperationError");
    }
    const device = await requestDevice.call(this, descriptor);
    const entry = { device, lost: null };
    device.lost.then((info) => (entry.lost = info.reason));
    knz.devices.push(entry);
    if (delay) await new Promise((resolve) => setTimeout(resolve, delay));
    return device;
  };
  const configure = GPUCanvasContext.prototype.configure;
  GPUCanvasContext.prototype.configure = function (config) {
    knz.configures.push({ format: config.format, viewFormats: [...(config.viewFormats ?? [])] });
    return configure.call(this, config);
  };
  const createRenderPipeline = GPUDevice.prototype.createRenderPipeline;
  GPUDevice.prototype.createRenderPipeline = function (descriptor) {
    if (knz.failPipelines) {
      this.createBuffer({ size: 4, usage: GPUBufferUsage.MAP_READ | GPUBufferUsage.MAP_WRITE }); // invalid usage: a validation error
      if (knz.afterPipeline) queueMicrotask(knz.afterPipeline);
      knz.afterPipeline = null;
    }
    return createRenderPipeline.call(this, descriptor);
  };
}

/**
 * A page of the harness with the hooks, `query` added to the URL. Page errors land in `errors`; the backend
 * of every map module the page fetched, in order, in `page.modulesFetched`.
 */
async function harnessPage(browser, query, errors) {
  const page = await browser.newPage({ viewport: { width: WIDTH, height: HEIGHT }, deviceScaleFactor: 1 });
  page.on("pageerror", (error) => errors.push(error.message));
  page.modulesFetched = [];
  page.on("request", (request) => {
    const fetched = /\/pkg-(webgpu|webgl2)\/knz_ffi_bg\.wasm$/.exec(new URL(request.url()).pathname);
    if (fetched) page.modulesFetched.push(fetched[1]);
  });
  await page.addInitScript(installHooks);
  await page.goto(`${origin}/index.html?lang=en&motion=reduced${query}`);
  await page.waitForFunction(() => window.knzHarness?.memory);
  return page;
}

/** Opens the package through the file picker and waits for the first frame. */
async function openPackage(page, label) {
  await page.setInputFiles("#file", packagePath);
  const timings = await page.evaluate(() => window.knzHarness.ready.catch((e) => ({ error: String(e?.message ?? e) })));
  assert.equal(timings.error, undefined, `${label}: ${timings.error}`);
  assert.equal(timings.firstFrameStatus, 0, `${label}: the first frame was not presented`);
  return timings;
}

/**
 * How each WebGPU device the page opened was lost (`null`: not lost), after giving the browser up to `ms` to
 * report all but one of them, in the order the browser handed them over.
 */
async function devicesLost(page, ms = 2000) {
  return page.evaluate(async (ms) => {
    const deadline = performance.now() + ms;
    while (__knz.devices.filter((d) => d.lost === null).length > 1 && performance.now() < deadline) await new Promise((r) => setTimeout(r, 20));
    return __knz.devices.map((d) => d.lost);
  }, ms);
}

/**
 * One browser drawing with `backend`: chosen by the harness itself unless `only`, when the page is told to
 * use that backend alone. Only that backend's module may be fetched.
 */
async function run({ browserType, launch, backend, only, hardware, rasteriser }) {
  const label = `${browserType.name()} ${backend}${only ? " only" : ""}${hardware ? " (hardware adapter)" : ""}`;
  const browser = await browserType.launch(launch);
  const errors = [];
  try {
    const page = await harnessPage(browser, only ? `&backend=${only}` : "", errors);
    const timings = await openPackage(page, label);
    assert.equal(timings.backend, backend, `${label}: chose ${timings.backend}`);
    assert.deepEqual(page.modulesFetched, [backend], `${label}: wasm modules fetched`);

    // Labels: records in wasm memory, mirrored as DOM, and a pick on one of them.
    const labels = await page.evaluate((frameBytes) => {
      const h = window.knzHarness;
      const shown = h.map.renderFrame(0);
      const frame = new DataView(h.memory.buffer, h.map.framePtr(), frameBytes);
      const records = new DataView(h.memory.buffer, h.map.labelsPtr(), shown * 20);
      const catalog = JSON.parse(h.map.call("map.labels_catalog", "")).labels;
      const list = Array.from({ length: shown }, (_, i) => ({
        size: records.getUint16(i * 20, true),
        id: records.getUint32(i * 20 + 4, true),
        x: records.getFloat32(i * 20 + 8, true),
        y: records.getFloat32(i * 20 + 12, true),
      }));
      const poi = list.find((l) => catalog[l.id]?.kind === "poi");
      const hit = poi && JSON.parse(h.map.call("map.pick", JSON.stringify({ x_pt: poi.x, y_pt: poi.y }))).hit;
      return {
        shown,
        frameSize: frame.getUint32(0, true),
        visible: frame.getUint32(8, true),
        total: frame.getUint32(12, true),
        list,
        catalogSize: catalog.length,
        dom: document.querySelectorAll(".label:not([hidden])").length,
        picked: poi ? [catalog[poi.id].poi_id, hit?.poi_id] : null,
        view: JSON.parse(h.map.describe()).view,
      };
    }, FRAME_BYTES);
    assert.equal(labels.frameSize, FRAME_BYTES);
    assert.ok(labels.shown > 0 && labels.shown === labels.visible && labels.total >= labels.visible, `${label}: ${labels.shown} labels`);
    for (const l of labels.list) {
      assert.equal(l.size, 20);
      assert.ok(l.id < labels.catalogSize && l.x >= 0 && l.x <= WIDTH && l.y >= 0 && l.y <= HEIGHT, `${label}: label ${JSON.stringify(l)}`);
    }
    assert.equal(labels.dom, labels.shown, `${label}: DOM labels`);
    assert.ok(labels.picked && labels.picked[0] === labels.picked[1], `${label}: a tap on a POI's label picks that POI: ${labels.picked}`);
    for (const key of ["azimuth_rad", "tilt_rad", "span_m"]) assert.ok(Number.isFinite(labels.view[key]), `${label}: view.${key}`);

    // WebGPU: how the canvas was configured, and on what adapter.
    let colour = "";
    let encoded = false;
    if (backend === "webgpu") {
      const { adapter, configure } = await page.evaluate(async () => {
        const info = (await navigator.gpu.requestAdapter())?.info;
        return { adapter: { fallback: info?.isFallbackAdapter, vendor: info?.vendor, architecture: info?.architecture }, configure: __knz.configures.at(-1) };
      });
      assert.equal(adapter.fallback, !hardware, `${label}: adapter ${JSON.stringify(adapter)}`);
      const srgbView = configure.viewFormats.some((f) => f.endsWith("-srgb"));
      // A hardware adapter honours sRGB views: blending then happens on linear values, as natively.
      if (hardware) assert.ok(srgbView, `${label}: drawn without an sRGB view: ${JSON.stringify(configure)}`);
      encoded = !srgbView;
      colour = `; adapter ${adapter.vendor} ${adapter.architecture}${adapter.fallback ? " (fallback)" : ""}, canvas ${configure.format}${srgbView ? ` through ${configure.viewFormats}` : ", sRGB encoded in the shaders"}`;
    }

    // The plan is opaque, the same on either colour path. The ghost shot is compared with the reference of the
    // path taken, except on a hardware adapter: there it must match the native, linear one whatever the path.
    const ghost = encoded && !hardware ? "ghost_1f_route_plain_encoded" : "ghost_1f_route_plain";
    const before = [];
    for (const shot of ["plan_2d_plain", ghost]) before.push(comparePixels(label, shot, await shotPixels(page, shot), rasteriser));

    // Lose the device (WebGPU) or the context (WebGL2) while the frame loop is idle: the harness
    // must notice on its own, with no frame asked for, and attach a fresh canvas.
    const lost = await page.evaluate(async (backend) => {
      const h = window.knzHarness;
      const recoveries = h.timings.recoveries ?? 0;
      if (backend === "webgpu") __knz.devices.at(-1).device.destroy();
      else h.canvas.getContext("webgl2").getExtension("WEBGL_lose_context").loseContext();
      const deadline = performance.now() + 10_000;
      while ((h.timings.recoveries ?? 0) === recoveries && performance.now() < deadline) await new Promise((resolve) => setTimeout(resolve, 50));
      return { recovered: (h.timings.recoveries ?? 0) > recoveries, ms: h.timings.lastRecoveryMs, backend: h.backend };
    }, backend);
    assert.ok(lost.recovered, `${label}: no recovery after the ${backend === "webgpu" ? "device" : "context"} was lost`);
    assert.equal(lost.backend, backend, `${label}: recovered on ${lost.backend}`);
    const after = comparePixels(`${label} after recovery`, ghost, await shotPixels(page, ghost), rasteriser);

    // No filter: a dropped device's late errors and its loss never reach the new device's sink.
    const gpuErrors = await page.evaluate(() => window.knzHarness.errors);
    assert.deepEqual(gpuErrors, [], `${label}: GPU errors`);
    assert.deepEqual(errors, [], `${label}: page errors`);
    assert.deepEqual(page.modulesFetched, [backend], `${label}: wasm modules fetched by the end`);
    const t = timings;
    console.log(
      `${label}: ok. only the ${backend} module fetched; init ${t.initMs.toFixed(1)} ms, open ${t.openMs.toFixed(1)} ms, map ${t.mapMs.toFixed(1)} ms, gpu ${t.gpuMs.toFixed(1)} ms, first frame ${t.firstFrameMs.toFixed(1)} ms; ` +
        `${labels.shown} labels${colour}; recovered in ${lost.ms.toFixed(1)} ms\n  ${[...before, `after recovery ${after}`].join("\n  ")}`,
    );
  } finally {
    await browser.close();
  }
}

/**
 * Chromium only (it has both backends): the runtime fallback from WebGPU to WebGL2 across modules, a superseded
 * WebGPU attach, overlapping attaches, a second file during an attach, a second package's labels, a pixel ratio change.
 */
async function attachChecks() {
  const label = "chromium attach";
  const browser = await chromium.launch({ args: CHROMIUM_SWIFTSHADER });
  const errors = [];
  try {
    // 1. Every WebGPU render pipeline raises a validation error. The harness chose WebGPU (SwiftShader hands out an
    // adapter) and loaded only its module; the attach fails, the WebGPU module's map and package are freed, the
    // WebGL2 module is loaded, the package reopened on it, and the map drawn on a fresh canvas.
    let page = await harnessPage(browser, "&knz-test=fail-webgpu-pipelines", errors);
    assert.deepEqual(page.modulesFetched, ["webgpu"], `${label}: the page loaded the WebGPU module alone`);
    const timings = await openPackage(page, `${label} fallback`);
    const fallback = await page.evaluate(() => {
      const h = window.knzHarness;
      return { tried: h.fallbacks, canvases: document.querySelectorAll("#stage canvas").length, module: h.module.backend, compiled: h.module.glue.KnzMap.compiledBackends() };
    });
    assert.equal(timings.backend, "webgl2", `${label}: a WebGPU attach with validation errors resolved: ${JSON.stringify(fallback.tried)}`);
    assert.deepEqual(page.modulesFetched, ["webgpu", "webgl2"], `${label}: modules fetched`);
    assert.deepEqual([fallback.module, fallback.compiled], ["webgl2", ["webgl2"]], `${label}: the map is on the WebGL2 module`);
    assert.equal(fallback.tried.length, 1);
    assert.equal(fallback.tried[0].backend, "webgpu");
    assert.match(fallback.tried[0].error, /^gpu_validation: /);
    assert.equal(fallback.canvases, 1, `${label}: the failed WebGPU canvas is still in the page`);
    assert.deepEqual(await devicesLost(page), ["destroyed"], `${label}: the rejected WebGPU device was not destroyed`);
    const fell = comparePixels(`${label} fallback`, "plan_2d_plain", await shotPixels(page, "plan_2d_plain"), "swiftshader");
    await page.close();

    // 1b. A WebGPU attach whose pipelines fail, superseded (detach) right after it made them, before its error
    // scopes answer: it resolves cancelled but still drops the device, so the next attach opens a new one and
    // fails too, instead of reusing the bad pipelines and resolving to a blank canvas.
    page = await harnessPage(browser, "&backend=webgpu", errors);
    await openPackage(page, `${label} superseded`);
    const superseded = await page.evaluate(async ({ width, height }) => {
      const make = () => {
        const c = document.createElement("canvas");
        [c.width, c.height] = [width, height];
        return c;
      };
      const h = window.knzHarness;
      h.map.resetGpu(); // the next attach opens a new device, whose pipelines fail
      h.canvas.remove();
      __knz.failPipelines = true;
      __knz.afterPipeline = () => h.map.detach();
      const first = await h.map.attach(make(), "webgpu");
      const detached = __knz.afterPipeline === null;
      const next = await h.map.attach(make(), "webgpu").then(
        (describe) => ({ describe }),
        (error) => ({ error: String(error?.message ?? error) }),
      );
      // The browser refuses a device to an attach superseded while it waited: cancelled all the same, not a
      // failure a page would fall back on.
      __knz.failPipelines = false;
      const requested = __knz.requested;
      [__knz.delayNextDeviceMs, __knz.failNextDevice] = [200, true];
      const refused = h.map.attach(make(), "webgpu");
      while (__knz.requested === requested) await new Promise((resolve) => setTimeout(resolve, 1));
      h.map.detach();
      const refusedSuperseded = await refused.then(
        (describe) => describe,
        (error) => `rejected: ${error?.message ?? error}`,
      );
      // Not superseded, the same refusal is an error.
      __knz.failNextDevice = true;
      const refusedAlone = await h.map.attach(make(), "webgpu").then(
        (describe) => describe,
        (error) => `rejected: ${error?.message ?? error}`,
      );
      return { first, detached, next, refusedSuperseded, refusedAlone };
    }, { width: WIDTH, height: HEIGHT });
    assert.ok(superseded.detached, `${label}: the superseded attach made no pipeline`);
    assert.equal(superseded.first, '{"cancelled":true}', `${label}: the superseded attach resolved ${superseded.first}`);
    assert.match(superseded.next.error ?? "", /^gpu_validation: /, `${label}: an attach after a superseded one with validation errors: ${JSON.stringify(superseded.next)}`);
    assert.equal(superseded.refusedSuperseded, '{"cancelled":true}', `${label}: a superseded attach refused a device`);
    assert.match(superseded.refusedAlone, /^rejected: /, `${label}: an attach refused a device`);
    await page.close();

    // 2. Two overlapping WebGPU attaches: the older one held up 400 ms in requestDevice, the newer one ready first.
    page = await harnessPage(browser, "&backend=webgpu", errors);
    await openPackage(page, `${label} overlap`);
    const overlap = await page.evaluate(async ({ width, height }) => {
      const make = () => {
        const c = document.createElement("canvas");
        [c.width, c.height] = [width, height];
        return c;
      };
      const h = window.knzHarness;
      h.map.resetGpu(); // the device of the first attach: destroyed, not left to the garbage collector
      h.canvas.remove();
      const stage = document.getElementById("stage");
      const [older, newer] = [make(), make()];
      stage.prepend(older, newer);
      const requested = __knz.requested;
      __knz.delayNextDeviceMs = 400;
      const first = h.map.attach(older, "webgpu");
      while (__knz.requested === requested) await new Promise((resolve) => setTimeout(resolve, 1));
      const results = await Promise.all([first, h.map.attach(newer, "webgpu")]);
      older.remove();
      h.canvas = newer;
      return { results };
    }, { width: WIDTH, height: HEIGHT });
    assert.equal(overlap.results[0], '{"cancelled":true}', `${label}: the older attach resolved ${overlap.results[0]}`);
    assert.ok(JSON.parse(overlap.results[1]).view, `${label}: the newer attach resolved ${overlap.results[1]}`);
    const lostInOverlap = await devicesLost(page);
    assert.deepEqual(lostInOverlap.map((l) => l ?? "kept").sort(), ["destroyed", "destroyed", "kept"], `${label}: the reset device and the superseded attach's device are destroyed, the newer one's kept: ${lostInOverlap}`);
    // The newer canvas shows the station: the older attach did not take the map from it.
    const overlapped = comparePixels(`${label} overlap`, "plan_2d_plain", await shotPixels(page, "plan_2d_plain"), "swiftshader");
    await page.close();

    // 3. A second file while the first one's attach waits for its device: one canvas, the second map's.
    page = await harnessPage(browser, "&backend=webgpu&knz-delay-device=400", errors);
    await page.setInputFiles("#file", packagePath);
    await page.waitForFunction(() => __knz.devices.length === 1); // the first attach is waiting
    await page.setInputFiles("#file", []); // the same file again fires no change event otherwise
    await openPackage(page, `${label} reopen`);
    const reopened = await page.evaluate(() => {
      const canvases = [...document.querySelectorAll("#stage canvas")];
      return { count: canvases.length, attached: canvases[0] === window.knzHarness.canvas, devices: __knz.devices.length };
    });
    assert.equal(reopened.count, 1, `${label}: ${reopened.count} canvases after a second file`);
    assert.ok(reopened.attached, `${label}: the canvas left is not the attached one`);
    assert.deepEqual(await devicesLost(page), ["destroyed", null], `${label}: the first file's device is destroyed, the second's kept`);
    const reopenedPixels = comparePixels(`${label} reopen`, "plan_2d_plain", await shotPixels(page, "plan_2d_plain"), "swiftshader");
    await page.close();

    // 4. A second package after a first: the label elements the harness pools must show the second one's
    // text. The second opening of the file gets every name replaced by "B<label id>".
    page = await harnessPage(browser, "&backend=webgl2", errors);
    await openPackage(page, `${label} first package`);
    await page.evaluate(() => {
      const { KnzMap } = window.knzHarness.module.glue;
      const call = KnzMap.prototype.call;
      KnzMap.prototype.call = function (method, payload) {
        const result = call.call(this, method, payload);
        if (method !== "map.labels_catalog") return result;
        const catalog = JSON.parse(result);
        catalog.labels.forEach((entry, id) => (entry.name = `B${id}`));
        return JSON.stringify(catalog);
      };
    });
    await page.setInputFiles("#file", []);
    await openPackage(page, `${label} second package`);
    const relabelled = await page.evaluate(() => [...document.querySelectorAll(".label:not([hidden])")].map((el) => [el.dataset.id, el.textContent]));
    assert.ok(relabelled.length > 0, `${label}: no labels after a second package`);
    const stale = relabelled.filter(([id, text]) => text !== `B${id}`);
    assert.deepEqual(stale, [], `${label}: labels of the second package show the first one's text`);

    // 5. Only the pixel ratio changes (no element resizes): the canvas and the viewport follow it. Chromium's
    // emulation changes the ratio but fires no media query change event, so the test fires it on the
    // resolution query the harness listens to, then checks that the harness listens again at the new ratio.
    const cdp = await page.context().newCDPSession(page);
    await cdp.send("Emulation.setDeviceMetricsOverride", { width: WIDTH, height: HEIGHT, deviceScaleFactor: 2, mobile: false });
    const ratio = await page.evaluate(async () => {
      const queries = () => __knz.mediaQueries.filter((q) => q.media.includes("resolution"));
      const before = queries().length;
      queries().at(-1)?.dispatchEvent(new Event("change"));
      await new Promise(requestAnimationFrame);
      return { before, queries: queries().map((q) => q.media), width: window.knzHarness.canvas.width, dpr: devicePixelRatio };
    });
    assert.equal(ratio.dpr, 2, `${label}: the emulated pixel ratio`);
    assert.equal(ratio.width, 2 * WIDTH, `${label}: canvas ${ratio.width} px wide at pixel ratio 2, ${2 * WIDTH} expected`);
    assert.ok(ratio.before > 0 && /\b2dppx\b/.test(ratio.queries.at(-1)), `${label}: no resolution query at the new ratio: ${ratio.queries}`);
    await page.close();

    assert.deepEqual(errors, [], `${label}: page errors`);
    console.log(
      `${label}: ok. a WebGPU validation error falls back to the WebGL2 module, the package reopened there (${fallback.tried[0].error.slice(0, 60)}…); ` +
        `a WebGPU attach superseded before its errors arrive still drops its device, and one refused a device resolves cancelled; overlapping attaches: the older resolves cancelled, ` +
        `the newer draws; a second file during an attach leaves one canvas; a second package shows its own labels; ` +
        `a pixel ratio change resizes the canvas\n  ` +
        [`fallback ${fell}`, `overlap ${overlapped}`, `reopen ${reopenedPixels}`].join("\n  "),
    );
  } finally {
    await browser.close();
  }
}

/** A Chromium with a hardware WebGPU adapter, or why there is none. */
async function hardwareAdapter() {
  const browser = await chromium.launch({ args: CHROMIUM_HARDWARE });
  try {
    const page = await browser.newPage();
    await page.goto(`${origin}/index.html`);
    return await page.evaluate(async () => {
      if (!navigator.gpu) return { error: "no navigator.gpu" };
      const adapter = await navigator.gpu.requestAdapter();
      if (!adapter) return { error: "no WebGPU adapter" };
      return adapter.info.isFallbackAdapter ? { error: `only a fallback adapter (${adapter.info.vendor} ${adapter.info.architecture})` } : { vendor: adapter.info.vendor };
    });
  } finally {
    await browser.close();
  }
}

const loud = (lines) => console.log(["", "!".repeat(78), ...lines.map((l) => `!!  ${l}`), "!".repeat(78), ""].join("\n"));
// Every browser is left to choose its backend. Chromium on SwiftShader with WebGPU enabled has an adapter and
// takes WebGPU; Chromium as it ships on Linux has `navigator.gpu` but no adapter, and Firefox headless no
// `navigator.gpu`: both must draw with the WebGL2 module alone. (`backend=` pages are in the attach checks.)
const runs = [
  { name: "chromium-webgpu", go: () => run({ browserType: chromium, launch: { args: CHROMIUM_SWIFTSHADER }, backend: "webgpu", rasteriser: "swiftshader" }) },
  { name: "chromium-webgl2", go: () => run({ browserType: chromium, launch: { args: CHROMIUM_NO_WEBGPU }, backend: "webgl2", rasteriser: "swiftshader" }) },
  { name: "chromium-attach", go: attachChecks },
];
if (flag("skip-firefox")) loud(["FIREFOX SKIPPED (--skip-firefox): Firefox WebGL2 was NOT tested."]);
else runs.push({ name: "firefox-webgl2", go: () => run({ browserType: firefox, launch: {}, backend: "webgl2", rasteriser: "gpu" }) });
const hardware = await hardwareAdapter();
if (hardware.error && !flag("require-hardware")) {
  loud([`HARDWARE WEBGPU SKIPPED: ${hardware.error}.`, "Only SwiftShader WebGPU was tested; pass --require-hardware to make this a failure."]);
} else {
  runs.push({ name: "hardware-webgpu", go: () => run({ browserType: chromium, launch: { args: CHROMIUM_HARDWARE }, backend: "webgpu", hardware: true, rasteriser: "gpu" }) });
}
const only = option("only");
if (only) runs.splice(0, runs.length, ...runs.filter((r) => r.name === only));

let failed = 0;
for (const { name, go } of runs) {
  try {
    if (name === "hardware-webgpu" && hardware.error) throw new Error(`no hardware WebGPU adapter: ${hardware.error}`);
    await go();
  } catch (error) {
    failed++;
    console.error(`${name}: FAILED\n  ${String(error.message ?? error).replaceAll("\n", "\n  ")}`);
  }
}
server.close();
console.log(failed ? `browser smoke: ${failed} of ${runs.length} failed` : `browser smoke: ok (${runs.length} runs: ${runs.map((r) => r.name).join(", ")})`);
process.exit(failed || !runs.length ? 1 : 0);
