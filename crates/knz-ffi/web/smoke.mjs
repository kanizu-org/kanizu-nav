// Browser smoke test of the wasm map, driven through the dev harness page.
// Run by `crates/knz-ffi/browser-smoke.sh`, which builds everything it needs:
//
//   node crates/knz-ffi/web/smoke.mjs --package STATION.knznav --reference plan_2d_plain.png
//
// For each browser and backend: open the package through the harness's file
// picker (`KnzPackageBuilder`), check the backend that was chosen, the first
// frame, the label records and a pick, then put the map in the view the native
// reference shows and compare pixels; last, lose the device or the WebGL
// context and check that the harness comes back drawing the same pixels.

import assert from "node:assert/strict";
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";

const here = path.dirname(fileURLToPath(import.meta.url));
const args = Object.fromEntries(process.argv.slice(2).reduce((pairs, arg, i, all) => (arg.startsWith("--") ? [...pairs, [arg.slice(2), all[i + 1]]] : pairs), []));
const packagePath = args.package;
const referencePath = args.reference;
assert.ok(packagePath && referencePath, "usage: smoke.mjs --package STATION.knznav --reference plan_2d_plain.png");
const [WIDTH, HEIGHT] = (args.size ?? "640x400").split("x").map(Number);

// Playwright is not a dependency of the repo: `npm i --no-save playwright` next to this file, or PLAYWRIGHT_MODULE.
const require = createRequire(import.meta.url);
const { chromium, firefox } = require(process.env.PLAYWRIGHT_MODULE ? path.join(process.env.PLAYWRIGHT_MODULE, "node_modules", "playwright") : "playwright");

// SwiftShader for both APIs. Without an ANGLE backend the headless shell has no
// shared-image backing for a WebGPU canvas and destroys the device after a frame.
const CHROMIUM_ARGS = ["--enable-unsafe-webgpu", "--use-angle=swiftshader", "--use-webgpu-adapter=swiftshader", "--enable-features=Vulkan"];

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

// ---- what each run checks --------------------------------------------------------

const reference = fs.readFileSync(referencePath).toString("base64");
/** Pixels compared: a 16 × 10 grid, inset from the edges, plus the four corners. */
const SAMPLES = [
  ...Array.from({ length: 160 }, (_, i) => [Math.round(((i % 16) + 0.5) * (WIDTH / 16)), Math.round((Math.floor(i / 16) + 0.5) * (HEIGHT / 10))]),
  [1, 1],
  [WIDTH - 2, 1],
  [1, HEIGHT - 2],
  [WIDTH - 2, HEIGHT - 2],
];
/** Per channel. Rasterisers differ at edges and in shadow filtering, not in colour. */
const TOLERANCE = 6;
const MIN_MATCHING = 0.9;

/** In the page: the reference view, settled, drawn, read back in the same task. */
async function canvasPixels(page) {
  return page.evaluate(
    async ({ reference, samples }) => {
      const h = window.knzHarness;
      const call = (method, payload) => JSON.parse(h.map.call(method, payload ? JSON.stringify(payload) : ""));
      call("map.set_reduced_motion", { reduced: true });
      call("map.set_mode", { mode: "plan_2d" });
      call("map.set_floor", { level_id: "level-1f" });
      call("map.pick", { x_pt: -1, y_pt: -1, select: true }); // clears any highlight
      call("map.frame_station");
      for (let i = 0; i < 4; i++) h.map.renderFrame(5);
      const status = new DataView(h.memory.buffer, h.map.framePtr(), 72).getUint8(7);
      const { width, height } = h.canvas;
      const read = (source) => {
        const ctx = new OffscreenCanvas(width, height).getContext("2d", { colorSpace: "srgb" });
        ctx.drawImage(source, 0, 0);
        const data = ctx.getImageData(0, 0, width, height).data;
        return samples.map(([x, y]) => [...data.slice((y * width + x) * 4, (y * width + x) * 4 + 3)]);
      };
      const got = read(h.canvas); // same task as the frame: the drawing buffer is still there
      const png = await createImageBitmap(await (await fetch(`data:image/png;base64,${reference}`)).blob(), { colorSpaceConversion: "none" });
      return { status, size: [width, height], got, want: read(png), referenceSize: [png.width, png.height] };
    },
    { reference, samples: SAMPLES },
  );
}

function comparePixels(label, result) {
  assert.equal(result.status, 0, `${label}: the reference frame was not presented`);
  assert.deepEqual(result.size, [WIDTH, HEIGHT], `${label}: canvas size`);
  assert.deepEqual(result.referenceSize, [WIDTH, HEIGHT], `${label}: reference size`);
  const diff = (a, b) => Math.max(...a.map((v, i) => Math.abs(v - b[i])));
  const diffs = result.got.map((px, i) => diff(px, result.want[i]));
  const matching = diffs.filter((d) => d <= TOLERANCE).length / diffs.length;
  const corners = diffs.slice(-4);
  const worst = diffs.map((d, i) => [d, i]).sort((a, b) => b[0] - a[0]).slice(0, 3).map(([d, i]) => `(${SAMPLES[i]}) got ${result.got[i]} want ${result.want[i]}`);
  const summary = `${(matching * 100).toFixed(1)}% of ${diffs.length} pixels within ${TOLERANCE}; corners ${result.got.slice(-4).map((p) => p.join(",")).join(" ")} want ${result.want.slice(-4)[0]}`;
  // The backdrop is a flat colour: off there means the colour pipeline is wrong (sRGB encoding, format), not the rasteriser.
  assert.ok(corners.every((d) => d <= 2), `${label}: backdrop differs from the native reference: ${summary}; worst ${worst.join("; ")}`);
  assert.ok(matching >= MIN_MATCHING, `${label}: ${summary}; worst ${worst.join("; ")}`);
  return summary;
}

async function run(browserType, launch, backend) {
  const label = `${browserType.name()} ${backend}`;
  const browser = await browserType.launch(launch);
  const errors = [];
  try {
    const page = await browser.newPage({ viewport: { width: WIDTH, height: HEIGHT }, deviceScaleFactor: 1 });
    page.on("pageerror", (error) => errors.push(error.message));
    // Lets the WebGPU run lose its device the way a browser would: `GPUDevice.destroy()`.
    await page.addInitScript(() => {
      if (!globalThis.GPUAdapter) return;
      const request = GPUAdapter.prototype.requestDevice;
      GPUAdapter.prototype.requestDevice = async function (descriptor) {
        const device = await request.call(this, descriptor);
        (globalThis.__knzDevices ||= []).push(device);
        return device;
      };
    });
    await page.goto(`${origin}/index.html?backend=${backend}&lang=en`);
    await page.waitForFunction(() => window.knzHarness?.memory);
    await page.setInputFiles("#file", packagePath);
    const timings = await page.evaluate(() => window.knzHarness.ready.catch((e) => ({ error: String(e?.message ?? e) })));
    assert.equal(timings.error, undefined, `${label}: ${timings.error}`);
    assert.equal(timings.backend, backend, `${label}: chose ${timings.backend}`);
    assert.equal(timings.firstFrameStatus, 0, `${label}: the first frame was not presented`);

    // Labels: records in wasm memory, mirrored as DOM, and a pick on one of them.
    const labels = await page.evaluate(() => {
      const h = window.knzHarness;
      const shown = h.map.renderFrame(0);
      const frame = new DataView(h.memory.buffer, h.map.framePtr(), 72);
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
    });
    assert.equal(labels.frameSize, 72);
    assert.ok(labels.shown > 0 && labels.shown === labels.visible && labels.total >= labels.visible, `${label}: ${labels.shown} labels`);
    for (const l of labels.list) {
      assert.equal(l.size, 20);
      assert.ok(l.id < labels.catalogSize && l.x >= 0 && l.x <= WIDTH && l.y >= 0 && l.y <= HEIGHT, `${label}: label ${JSON.stringify(l)}`);
    }
    assert.equal(labels.dom, labels.shown, `${label}: DOM labels`);
    assert.ok(labels.picked && labels.picked[0] === labels.picked[1], `${label}: a tap on a POI's label picks that POI: ${labels.picked}`);
    for (const key of ["azimuth_rad", "tilt_rad", "span_m"]) assert.ok(Number.isFinite(labels.view[key]), `${label}: view.${key}`);

    const before = comparePixels(label, await canvasPixels(page));

    // Lose the device (WebGPU) or the context (WebGL2); the harness attaches a fresh canvas.
    const lost = await page.evaluate(async (backend) => {
      const h = window.knzHarness;
      const recoveries = h.timings.recoveries ?? 0;
      if (backend === "webgpu") globalThis.__knzDevices.at(-1).destroy();
      else h.canvas.getContext("webgl2").getExtension("WEBGL_lose_context").loseContext();
      const deadline = performance.now() + 10_000;
      while ((h.timings.recoveries ?? 0) === recoveries && performance.now() < deadline) {
        h.wake(); // the next frame reports a lost device; the harness's own loop may be idle
        await new Promise((resolve) => setTimeout(resolve, 50));
      }
      return { recovered: (h.timings.recoveries ?? 0) > recoveries, ms: h.timings.lastRecoveryMs, backend: h.backend };
    }, backend);
    assert.ok(lost.recovered, `${label}: no recovery after the ${backend === "webgpu" ? "device" : "context"} was lost`);
    assert.equal(lost.backend, backend, `${label}: recovered on ${lost.backend}`);
    const after = comparePixels(`${label} after recovery`, await canvasPixels(page));

    const gpuErrors = await page.evaluate(() => window.knzHarness.errors.filter((e) => !e.startsWith("device lost (Destroyed)")));
    assert.deepEqual(gpuErrors, [], `${label}: GPU errors`);
    assert.deepEqual(errors, [], `${label}: page errors`);
    const t = timings;
    console.log(
      `${label}: ok. init ${t.initMs.toFixed(1)} ms, open ${t.openMs.toFixed(1)} ms, map ${t.mapMs.toFixed(1)} ms, gpu ${t.gpuMs.toFixed(1)} ms, first frame ${t.firstFrameMs.toFixed(1)} ms; ` +
        `${labels.shown} labels; pixels ${before}; recovered in ${lost.ms.toFixed(1)} ms, pixels ${after}`,
    );
  } finally {
    await browser.close();
  }
}

const runs = [
  [chromium, { args: CHROMIUM_ARGS }, "webgpu"],
  [chromium, { args: CHROMIUM_ARGS }, "webgl2"],
];
if (fs.existsSync(firefox.executablePath())) runs.push([firefox, {}, "webgl2"]);
else console.log(`firefox: skipped (not installed for this Playwright: npx playwright install firefox)`);
if (args.only) runs.splice(0, runs.length, ...runs.filter(([type, , backend]) => `${type.name()}-${backend}` === args.only));

let failed = 0;
for (const [type, launch, backend] of runs) {
  try {
    await run(type, launch, backend);
  } catch (error) {
    failed++;
    console.error(`${type.name()} ${backend}: FAILED\n  ${String(error.message ?? error).replaceAll("\n", "\n  ")}`);
  }
}
server.close();
console.log(failed ? `browser smoke: ${failed} of ${runs.length} failed` : `browser smoke: ok (${runs.length} runs)`);
process.exit(failed ? 1 : 0);
