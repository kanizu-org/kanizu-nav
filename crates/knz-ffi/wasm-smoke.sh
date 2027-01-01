#!/usr/bin/env sh
# Builds the wasm-bindgen surface for Node and drives it end to end against
# the synthetic demo station: info, search, routing under every profile, the
# one-tap detour, the step-free refusal, zero-copy mesh ranges and a staged
# package swap. Then builds the two map modules (`web-gpu`, `web-gl`) and
# drives a map with no surface on each over the synthetic interchange: the
# chunked package builder (the archive kept in JavaScript, out of wasm
# memory), frame and label records in wasm memory, pick, view calls,
# gestures and a session's route. Last, `web/knz-web.js` opens the package
# with both modules, their attach stood in for: only the WebGPU module is
# loaded when WebGPU draws, a failed WebGPU attach frees what it made and
# reopens the package on the WebGL2 module, and an abort frees everything.
# A panic inside the core would surface as a WebAssembly RuntimeError; any
# of those fails the run. Drawing is `browser-smoke.sh`'s.
#
# Trains come last: `KnzTransit` in a released module (feature `transit`),
# which takes checked documents and refuses everything synthetic, and in a
# demo module (`demo-transit`), where it drives two sessions of the synthetic
# two-station world through the start of a journey.
#
#   crates/knz-ffi/wasm-smoke.sh
#
# Needs wasm-pack, the wasm32-unknown-unknown target and node. Everything is
# built into a temporary directory; nothing is left in the source tree.
set -eu

cd "$(dirname "$0")/../.."
# rustup's own cargo first: a wrapper that forces a native linker (mold) cannot link wasm32.
cargo_bin=${CARGO_HOME:-$HOME/.cargo}/bin
[ -x "$cargo_bin/cargo" ] && PATH=$cargo_bin:$PATH
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

cargo run --quiet -p knz-core --features testkit --example knz_fixture -- "$work/demo.knznav"
wasm-pack build crates/knz-ffi --release --target nodejs --out-dir "$work/pkg" -- --no-default-features --features wasm

node - "$work/pkg/knz_ffi.js" "$work/demo.knznav" <<'JS'
const assert = require("node:assert/strict");
const fs = require("node:fs");
const [bindings, archivePath] = process.argv.slice(2);
const { KnzPackage, KnzSession, knzAbiVersion } = require(bindings);

const NOW_MS = 1_893_456_000_000;
const archive = fs.readFileSync(archivePath);
const pkg = new KnzPackage(archive, "full");
const session = new KnzSession(pkg);
const call = (method, payload) => JSON.parse(session.call(method, payload === undefined ? "" : JSON.stringify(payload)));
// The core reports failures as `code: message`; a trap is a RuntimeError instead.
const codeOf = (run) => {
  try {
    run();
  } catch (error) {
    assert.ok(!(error instanceof WebAssembly.RuntimeError), `the core panicked: ${error}`);
    return String(error.message).split(":")[0];
  }
  return "ok";
};
const connectorsOn = (route) => route.guidance.steps.map((step) => step.asset_id).filter(Boolean);
const request = (profile) => ({ from: { node_id: 100 }, to: { node_id: 201 }, profile, now_unix_ms: NOW_MS });

assert.equal(knzAbiVersion(), 5);

// info
const info = JSON.parse(pkg.infoJson());
assert.equal(info.station_id, "demo-central");
assert.equal(info.verification.content_hash, "verified");
assert.deepEqual(info.counts, { nodes: 35, edges: 43, pois: 19 });
assert.deepEqual(info.anonymous_connectors, { edges: 0, elevator_edges: 0, assets: 0 });
const summary = JSON.parse(pkg.summaryJson());
assert.deepEqual([summary.raw_floor_count, summary.dedup_floor_count, summary.all_store_aligned_64], [4, 3, true]);
assert.equal(JSON.parse(pkg.poisJson()).length, 19);

// search, in three scripts
for (const [text, locale] of [["トイレ", "ja"], ["といれ", "ja"], ["toilet", "en"], ["coin locker", "en"]]) {
  const { hits } = call("search.query", { text, locale });
  assert.ok(hits.length > 0, `no hits for ${text}`);
}
const nearest = call("search.query", { category: "restroom", rank_by_walking: { from: { node_id: 100 }, profile: "step_free" }, limit: 3 });
assert.ok(nearest.hits.length > 0 && nearest.hits.every((hit) => hit.distance !== undefined));

// route: every profile, on fresh outage data
const fresh = (outages) => ({
  station_id: "demo-central",
  generated_at: new Date(NOW_MS - 30_000).toISOString(),
  valid_until: new Date(NOW_MS + 600_000).toISOString(),
  outages: outages.map((asset_id) => ({ asset_id })),
});
assert.equal(call("route.plan", request("step_free")).stale_overlay_warning, true, "no overlay yet");
assert.equal(call("overlay.apply", fresh([])).applied, true);
assert.deepEqual(connectorsOn(call("route.plan", request("shortest"))), ["stairs-north"]);
assert.deepEqual(connectorsOn(call("route.plan", request("fastest"))), ["stairs-north"]);
const stepFree = call("route.plan", request("step_free"));
assert.equal(stepFree.outcome, "route");
assert.equal(stepFree.stale_overlay_warning, false);
assert.equal(stepFree.step_free, true);
assert.deepEqual(connectorsOn(stepFree), ["ev-a"]);
assert.ok(stepFree.guidance.steps.every((step) => step.step_free));

// one-tap "elevator blocked? reroute" from the elevator's guidance card
const card = stepFree.guidance.steps.findIndex((step) => step.asset_id === "ev-a");
const detour = call("route.reroute_avoiding", { step_index: card, request: request("step_free") });
assert.equal(detour.outcome, "route");
assert.deepEqual(connectorsOn(detour), ["ev-b"]);
assert.ok(detour.fence.overlay_revision > stepFree.fence.overlay_revision);

// second tap: no step-free way left. A typed refusal, never stairs.
const refused = call("route.reroute_avoiding", { asset_id: "ev-b", request: request("step_free") });
assert.equal(refused.outcome, "step_free_blocked_by_outage");
assert.deepEqual(refused.blocking_asset_ids, ["ev-a", "ev-b"]);
assert.equal(refused.non_step_free_alternative_available, true);
assert.equal(refused.hops, undefined);
assert.equal(refused.guidance, undefined);
assert.ok(refused.staff_assistance_pois.length > 0);
call("asset.clear_user_blocks");

// zero-copy mesh ranges: views over the buffer this script read, nothing copied out of WASM
const meshes = [...info.floors.map((floor) => floor.glb.path), info.circulation_glb.path, info.context_glb.path];
for (const path of meshes) {
  const [byteOffset, byteLen, aligned64] = pkg.glbRange(path);
  assert.equal(aligned64, 1);
  assert.equal(byteOffset % 64, 0);
  const view = new Uint8Array(archive.buffer, archive.byteOffset + byteOffset, byteLen);
  assert.equal(Buffer.from(view.subarray(0, 4)).toString("latin1"), "glTF");
  assert.equal(Buffer.compare(view, pkg.glbCopy(path)), 0, `${path}: the range and the core's bytes agree`);
}
for (const floor of info.floors) {
  for (const levelId of floor.level_ids) {
    assert.deepEqual([...pkg.floorGlbRange(levelId)], [...pkg.glbRange(floor.glb.path)]);
  }
}
assert.deepEqual([...pkg.floorGlbRange("level-1f")], [...pkg.floorGlbRange("level-1f-annex")], "one mesh per storey");
// The package keeps the array it was given and reads a mesh from it when asked: the archive is not copied into wasm memory.
const live = Buffer.from(archive);
const reading = new KnzPackage(live, "index");
const [meshAt] = reading.glbRange(meshes[0]);
live[meshAt + 40] ^= 0xff;
assert.equal(reading.glbCopy(meshes[0])[40], live[meshAt + 40], "the mesh is read from the page's array");
reading.free();
assert.equal(codeOf(() => pkg.floorGlbRange("level-9f")), "unknown_level");
assert.equal(codeOf(() => pkg.glbRange("3d/floors/9f.glb")), "missing_entry");

// positioning: sign scan (Tier 0), a sensor batch with a train wave (Tier 1)
assert.equal(call("position.estimate").estimate, null);
const fix = call("position.scan_anchor", { payload: "node:100", timestamp_ms: 0, pressure_hpa: 1008 });
assert.equal(fix.estimate.tier, "anchor");
assert.ok(fix.estimate.floor_locked);
const wave = (t) => (t >= 3_000 && t < 6_000 ? 2.0 : 0); // a 2 hPa piston wave, 3 s long
const baro = Array.from({ length: 120 }, (_, k) => ({ timestamp_ms: 100 + k * 100, pressure_hpa: 1008 + wave(100 + k * 100) }));
const moved = call("position.sensors", { baro, steps: [{ timestamp_ms: 9_000, step_length_m: 0.7, heading_deg: 90 }] });
assert.equal(moved.estimate.level_id, fix.estimate.level_id, "a train never moves the traveller to another floor");
assert.ok(moved.estimate.seq > fix.estimate.seq);
assert.ok(moved.estimate.baro.spikes_rejected_total >= 1);
assert.equal(codeOf(() => call("position.scan_anchor", { payload: "QR-nowhere", timestamp_ms: 20_000 })), "unknown_anchor");
// with guidance active, every fresh estimate reports progress along it
assert.equal(moved.route_progress, undefined, "no guidance, no progress");
assert.equal(call("route.plan", request("shortest")).outcome, "route");
const guided = call("position.scan_anchor", { payload: "knznav://anchor?node=100", timestamp_ms: 21_000 });
assert.equal(guided.anchor.matched, "node");
assert.equal(guided.route_progress.state, "on_route");
assert.ok(guided.route_progress.remaining_m > 0);
call("position.reset");

// staged package swap at a session boundary
const update = new KnzPackage(archive, "index");
assert.equal(session.stagePackage(pkg), false, "the pinned package is not an update");
assert.equal(session.stagePackage(update), true);
assert.equal(call("session.fence").package_generation, pkg.generation());
const commit = call("package.commit_staged");
assert.equal(commit.committed, true);
assert.deepEqual(commit.fence, { package_generation: update.generation(), overlay_revision: 0 });
assert.ok(update.generation() > pkg.generation());
assert.equal(call("package.commit_staged").committed, false);
assert.equal(call("route.plan", request("step_free")).stale_overlay_warning, true, "the overlay must be applied again");

// failures are typed errors, not traps
assert.equal(codeOf(() => session.call("no.such.method", "")), "unknown_method");
assert.equal(codeOf(() => session.call("route.plan", "{")), "invalid_request");
assert.equal(codeOf(() => call("route.plan", { ...request("step_free"), from: { node_id: 99_999 } })), "unknown_node");
assert.equal(codeOf(() => new KnzPackage(archive.subarray(0, archive.length - 7), "full")), "not_a_zip");
const tampered = Buffer.from(archive);
tampered[pkg.glbRange(meshes[0])[0] + 30] ^= 0xff;
assert.equal(codeOf(() => new KnzPackage(tampered, "full")), "checksum_mismatch", "a flipped mesh byte fails full verification");
// An array's length is read as a JavaScript number: past 512 MiB it is refused before anything is read,
// and one past 4 GiB does not wrap to a small length. (Stand-ins: no engine here holds 4 GiB.)
for (const length of [2 ** 32 + 10, 600 * 2 ** 20]) {
  const array = Object.create(Uint8Array.prototype, { length: { value: length }, subarray: { value: () => { throw new Error(`read ${length}`); } } });
  assert.equal(codeOf(() => new KnzPackage(array, "full")), "invalid_argument", `new KnzPackage of ${length} bytes`);
}

console.log(`wasm smoke: ok (${meshes.length} mesh ranges, ${info.counts.nodes} nodes)`);
JS

cargo run --quiet -p knz-scene --features testkit --example knz_scene_fixture -- "$work/station.knznav" >/dev/null
wasm-pack build crates/knz-ffi --release --target nodejs --out-dir "$work/webgpu" -- --no-default-features --features web-gpu
wasm-pack build crates/knz-ffi --release --target nodejs --out-dir "$work/webgl2" -- --no-default-features --features web-gl

for backend in webgpu webgl2; do
node - "$work/$backend/knz_ffi.js" "$work/station.knznav" "$PWD/crates/knz-ffi/web/knz-web.js" "$backend" <<'JS'
const assert = require("node:assert/strict");
const fs = require("node:fs");
const { pathToFileURL } = require("node:url");
const [bindings, archivePath, webGlue, backend] = process.argv.slice(2);
const { KnzMap, KnzPackage, KnzPackageBuilder, KnzSession, knzMemory, knzAbiVersion } = require(bindings);

const codeOf = (run) => {
  try {
    run();
  } catch (error) {
    assert.ok(!(error instanceof WebAssembly.RuntimeError), `the core panicked: ${error}`);
    return String(error.message).split(":")[0];
  }
  return "ok";
};

(async () => {
  const { FrameReader, FRAME_BYTES, LABEL_BYTES, SURFACE, LOAD_STAGE, LABEL_FLOOR_TAG, LABEL_MARKER, MARKER, ABI_VERSION } = await import(pathToFileURL(webGlue));
  assert.equal(knzAbiVersion(), 5);
  assert.equal(ABI_VERSION, knzAbiVersion(), "the glue reads the records of the module's ABI");
  const archive = fs.readFileSync(archivePath);
  const memory = knzMemory();
  assert.ok(memory instanceof WebAssembly.Memory);

  // The builder: chunks into one JavaScript array, read by the package on demand.
  const builder = new KnzPackageBuilder(archive.length);
  for (let at = 0; at < archive.length; at += 4093) builder.append(archive.subarray(at, at + 4093));
  assert.equal(builder.filled(), archive.length);
  const pkg = builder.finish("full");
  assert.equal(JSON.parse(pkg.infoJson()).verification.content_hash, "verified");
  assert.equal(codeOf(() => builder.finish("full")), "invalid_argument", "a builder is empty once finished");
  builder.free();
  const short = new KnzPackageBuilder(8);
  assert.equal(codeOf(() => short.append(archive.subarray(0, 9))), "invalid_argument", "no more than was reserved");
  short.append(archive.subarray(0, 4));
  assert.equal(codeOf(() => short.finish("full")), "invalid_argument", "nothing opens before every byte is in");
  // A chunk's length past 4 GiB does not wrap to a small one that fits.
  const wide = new KnzPackageBuilder(16);
  const chunk = Object.create(Uint8Array.prototype, { length: { value: 2 ** 32 + 4 } });
  assert.equal(codeOf(() => wide.append(chunk)), "invalid_argument", "a chunk of 4 GiB + 4 bytes");
  assert.equal(wide.filled(), 0);
  wide.free();
  short.free();
  // The length is a JavaScript number: nothing but a whole number of bytes up to 512 MiB.
  for (const len of [2 ** 32 + 10, 0xffff_0000, (512 << 20) + 1, NaN, Infinity, -1, -0.5, 10.5, undefined]) {
    assert.equal(codeOf(() => new KnzPackageBuilder(len)), "invalid_argument", `new KnzPackageBuilder(${String(len)})`);
  }
  const empty = new KnzPackageBuilder(0);
  assert.equal(empty.filled(), 0);
  empty.free();
  const tampered = new KnzPackageBuilder(archive.length);
  tampered.append(archive.subarray(0, archive.length - 7));
  tampered.append(new Uint8Array(7));
  assert.equal(codeOf(() => tampered.finish("full")), "not_a_zip");

  // A map with no surface: everything but the drawing.
  const map = new KnzMap(pkg);
  const described = JSON.parse(map.describe());
  assert.equal(described.package_generation, pkg.generation());
  assert.ok(described.label_count > 0);
  for (const key of ["azimuth_rad", "tilt_rad", "span_m"]) assert.ok(Number.isFinite(described.view[key]), `view.${key}`);
  assert.deepEqual(KnzMap.compiledBackends(), [backend], "one backend per module");
  assert.equal(map.gpuDescription(), undefined);
  assert.equal(codeOf(() => map.setViewport(780, 1688, 0, 0, 0, 0, 0)), "invalid_argument", "a scale factor of 0");
  map.setViewport(780, 1688, 2, 0, 0, 0, 0);

  const reader = new FrameReader(memory, map);
  const shown = map.renderFrame(0);
  const frame = reader.frameOut();
  assert.equal(new DataView(memory.buffer, map.framePtr(), FRAME_BYTES).getUint32(0, true), FRAME_BYTES);
  assert.equal(frame.surfaceStatus, SURFACE.SKIPPED, "no surface, nothing drawn");
  assert.ok(shown > 0 && frame.visibleLabels === shown && frame.labelsTotal >= shown);
  assert.equal(frame.packageGeneration, BigInt(pkg.generation()));
  assert.equal(frame.loadStage, LOAD_STAGE.STAGE_0_ACTIVE_2D, "Stage 0 before surface attach");
  assert.equal(frame.activeFloor3d, false);
  assert.equal(frame.readyFloorsCount, 0);
  assert.ok(frame.totalFloorsCount >= 3);
  assert.equal(typeof map.cameraAzimuthRad(), "number");
  assert.ok(Number.isFinite(map.cameraAzimuthRad()));
  assert.equal(map.stepLoad(4.0), LOAD_STAGE.STAGE_0_ACTIVE_2D);
  map.setMaxResident3dFloors(2);
  map.setMaxResident3dFloors(0);
  const catalog = JSON.parse(map.call("map.labels_catalog", "")).labels;
  assert.equal(catalog.length, described.label_count);
  const labels = [];
  reader.eachLabel(shown, (id, x, y, tier, flags) => labels.push({ id, x, y, tier, flags }));
  const raw = new DataView(memory.buffer, map.labelsPtr(), shown * LABEL_BYTES);
  for (const [i, label] of labels.entries()) {
    assert.equal(raw.getUint16(i * LABEL_BYTES, true), LABEL_BYTES);
    assert.ok(label.id < catalog.length && label.x >= 0 && label.x <= 390 && label.y >= 0 && label.y <= 844, JSON.stringify(label));
    assert.equal(Boolean(label.flags & LABEL_FLOOR_TAG), catalog[label.id].kind === "floor");
  }

  // A tap on a POI's label picks and highlights that POI.
  const poi = labels.find((label) => catalog[label.id].kind === "poi");
  const pick = JSON.parse(map.call("map.pick", JSON.stringify({ x_pt: poi.x, y_pt: poi.y, select: true })));
  assert.equal(pick.hit.poi_id, catalog[poi.id].poi_id);
  map.renderFrame(0);
  let selected = 0;
  reader.eachLabel(map.renderFrame(0), (id, x, y, tier, flags) => (selected += flags & 1));
  assert.equal(selected, 1, "one label carries KNZ_LABEL_SELECTED");

  // A host marker leads the records, flagged, with its id and class; [] clears it.
  const view = JSON.parse(map.call("map.clear_selection", ""));
  const spot = { id: 7, class: "designated_point", level_id: view.level_id, east_m: pick.hit.enu[0], north_m: pick.hit.enu[1] };
  assert.equal(JSON.parse(map.call("map.set_markers", JSON.stringify({ markers: [spot] }))).markers, 1);
  const marked = [];
  reader.eachLabel(map.renderFrame(0), (id, x, y, tier, flags) => marked.push({ id, x, y, tier, flags }));
  assert.ok(marked.length > 0 && marked[0].flags & LABEL_MARKER, JSON.stringify(marked[0]));
  assert.deepEqual([marked[0].id, marked[0].tier], [7, MARKER.DESIGNATED_POINT]);
  assert.equal(marked.filter((l) => l.flags & LABEL_MARKER).length, 1);
  const many = Array.from({ length: 65 }, (_, id) => ({ ...spot, id }));
  assert.equal(codeOf(() => map.call("map.set_markers", JSON.stringify({ markers: many }))), "invalid_request", "65 markers");
  assert.equal(JSON.parse(map.call("map.set_markers", JSON.stringify({ markers: [] }))).markers, 0);
  reader.eachLabel(map.renderFrame(0), (id, x, y, tier, flags) => assert.equal(flags & LABEL_MARKER, 0));
  assert.deepEqual(JSON.parse(map.call("map.route_floors", "")).floors, [], "no route, no legs");
  assert.equal(JSON.parse(map.call("map.show_route_floor", JSON.stringify({ leg_index: 0 }))).shown, false);

  // View calls: the camera comes back in the view state.
  const call = (method, payload) => JSON.parse(map.call(method, payload === undefined ? "" : JSON.stringify(payload)));
  assert.equal(call("map.set_reduced_motion", { reduced: true }).reduced_motion, true);
  assert.equal(call("map.set_theme", { scheme: "dark" }).theme, "dark");
  assert.equal(call("map.set_theme", { scheme: "light" }).theme, "light");
  assert.equal(codeOf(() => map.call("map.set_theme", JSON.stringify({ scheme: "sepia" }))), "invalid_request");
  assert.equal(call("map.set_mode", { mode: "oblique_3d" }).mode, "oblique_3d");
  const flown = call("map.fly_to", { azimuth_rad: 0.7, tilt_rad: 0.9, span_m: 120 });
  assert.ok(Math.abs(flown.azimuth_rad - 0.7) < 1e-4 && Math.abs(flown.span_m - 120) < 1e-3, JSON.stringify(flown));
  map.renderFrame(0.016); // reduced motion: the camera is there on the next frame
  assert.ok(Math.abs(map.cameraAzimuthRad() - 0.7) < 1e-4, "cameraAzimuthRad matches fly_to without JSON");
  map.gesture(195, 422, 0, 0, 1, 0.25, 0);
  assert.ok(Math.abs(map.cameraAzimuthRad() - 0.95) < 1e-4, "cameraAzimuthRad updates after gesture");
  assert.ok(Math.abs(call("map.set_explode", { factor: 1 }).azimuth_rad - 0.95) < 1e-4, "a twist turns the camera");
  assert.equal(call("map.set_floor", { level_id: "level-2f" }).level_id, "level-2f");
  assert.equal(codeOf(() => map.call("map.set_floor", JSON.stringify({ level_id: "level-9f" }))), "unknown_level");
  assert.equal(codeOf(() => map.call("map.no_such_method", "")), "unknown_method");
  map.gesture(NaN, 0, 0, 0, 1, 0, 0); // ignored, not a trap
  map.setSuspended(true);
  assert.equal((map.renderFrame(0), reader.frameOut().pacing), 0, "suspended: idle");
  map.setSuspended(false);
  map.detach(); // nothing attached: nothing happens
  map.resetGpu();

  // A short label buffer keeps the head of the list.
  const narrow = new KnzMap(pkg, 2);
  narrow.setViewport(780, 1688, 2, 0, 0, 0, 0);
  assert.equal(narrow.labelCapacity(), 2);
  assert.equal(narrow.renderFrame(0), 2);
  assert.ok(new FrameReader(memory, narrow).frameOut().labelsTotal > 2);
  narrow.free();
  assert.equal(codeOf(() => new KnzMap(pkg, 1 << 20)), "invalid_argument");

  // Attaching needs a browser: a backend this build lacks is a typed refusal, the other module's included.
  await assert.rejects(map.attach(undefined, "vulkan"), /^Error: unsupported_platform/);
  await assert.rejects(map.attach(undefined, backend === "webgpu" ? "webgl2" : "webgpu"), /^Error: unsupported_platform/);

  // The builder's array is JavaScript memory: reserving 64 MiB leaves the wasm memory as it was.
  const wasmBytes = memory.buffer.byteLength;
  const large = new KnzPackageBuilder(64 << 20);
  large.append(new Uint8Array(1 << 20));
  assert.equal(memory.buffer.byteLength, wasmBytes, "the archive is not held in wasm memory");
  large.free();

  // A grown memory detaches old views; the reader makes new ones.
  const before = memory.buffer;
  memory.grow(1024);
  assert.notEqual(memory.buffer, before, "64 MiB more grew the memory");
  map.renderFrame(0);
  assert.ok(reader.frameOut().visibleLabels > 0);

  // With a session: its route and fence reach the map without a lock.
  const session = new KnzSession(pkg);
  const routed = KnzMap.withSession(pkg, session);
  routed.setViewport(780, 1688, 2, 0, 0, 0, 0);
  const plan = JSON.parse(session.call("route.plan", JSON.stringify({ from: { node_id: 100 }, to: { node_id: 411 }, profile: "shortest", now_unix_ms: 0 })));
  assert.equal(plan.outcome, "route");
  assert.equal(JSON.parse(routed.call("map.frame_route", "")).framed, true);
  routed.renderFrame(0);
  assert.equal(new FrameReader(memory, routed).frameOut().packageGeneration, BigInt(pkg.generation()));
  routed.free();
  map.free();

  console.log(`wasm map smoke (${backend} module): ok (${shown} labels of ${catalog.length}, pick ${catalog[poi.id].poi_id})`);
})().catch((error) => {
  console.error(error);
  process.exit(1);
});
JS
done

node - "$work/webgpu/knz_ffi.js" "$work/webgl2/knz_ffi.js" "$work/station.knznav" "$PWD/crates/knz-ffi/web/knz-web.js" <<'JS'
const assert = require("node:assert/strict");
const fs = require("node:fs");
const { pathToFileURL } = require("node:url");
const [webgpuPath, webgl2Path, archivePath, webGlue] = process.argv.slice(2);
const glue = { webgpu: require(webgpuPath), webgl2: require(webgl2Path) };

(async () => {
  const { openMapWithFallback, loadMapModule } = await import(pathToFileURL(webGlue));
  const blob = new Blob([fs.readFileSync(archivePath)]);

  // Node has no canvas and no GPU: each module's attach is stood in for. `attaches[backend]` says how it ends.
  let attaches;
  const freedMaps = new WeakSet();
  const packagesFreed = { webgpu: 0, webgl2: 0 };
  for (const [backend, g] of Object.entries(glue)) {
    g.KnzMap.prototype.attach = function () {
      return attaches[backend](this);
    };
    const free = g.KnzPackage.prototype.free;
    g.KnzPackage.prototype.free = function () {
      packagesFreed[backend]++;
      return free.call(this);
    };
  }
  const draws = (map) => Promise.resolve(map.describe());
  const rejects = (map) => Promise.reject(new Error("gpu_validation: a pipeline was rejected"));
  // An attach the map's `free()` supersedes, as the real one: it resolves cancelled.
  const waits = (map) => new Promise((resolve) => (waits.pending = () => resolve(freedMaps.has(map) ? '{"cancelled":true}' : map.describe())));

  const setAdapter = (adapter) => {
    globalThis.isSecureContext = adapter;
    Object.defineProperty(globalThis.navigator, "gpu", { value: adapter ? { requestAdapter: async () => ({}) } : undefined, configurable: true });
  };
  const fresh = () => {
    const loads = [];
    const modules = Object.fromEntries(Object.keys(glue).map((backend) => [backend, async () => (loads.push(backend), glue[backend])]));
    const canvases = [];
    const makeCanvas = () => {
      const canvas = { removed: false, remove() { this.removed = true; } };
      canvases.push(canvas);
      return canvas;
    };
    const made = [];
    const create = (module, pkg) => {
      const session = new module.glue.KnzSession(pkg);
      const map = module.glue.KnzMap.withSession(pkg, session);
      map.setViewport(780, 1688, 2, 0, 0, 0, 0);
      const entry = { backend: module.backend, map, freed: 0 };
      made.push(entry);
      return { map, session, free() { entry.freed++; freedMaps.add(map); map.free(); session.free(); } };
    };
    for (const backend of Object.keys(packagesFreed)) packagesFreed[backend] = 0;
    return { loads, modules, canvases, makeCanvas, made, create };
  };

  // 1. A WebGPU adapter, and WebGPU draws: the WebGL2 module is never loaded.
  setAdapter(true);
  attaches = { webgpu: draws, webgl2: draws };
  let t = fresh();
  let opened = await openMapWithFallback({ modules: t.modules, blob, makeCanvas: t.makeCanvas, create: t.create });
  assert.equal(opened.backend, "webgpu");
  assert.deepEqual(t.loads, ["webgpu"], "the WebGL2 module was loaded on the WebGPU path");
  assert.ok(opened.pkg instanceof glue.webgpu.KnzPackage && opened.map instanceof glue.webgpu.KnzMap);
  assert.deepEqual(opened.tried, []);
  assert.equal(opened.canvas, t.canvases[0]);
  assert.ok(!opened.canvas.removed);
  assert.ok(opened.describe.label_count > 0);
  assert.equal(opened.map.renderFrame(0) > 0, true, "the map on the WebGPU module runs");
  assert.equal((await loadMapModule(t.modules)).backend, "webgpu", "loaded once, then cached");
  assert.deepEqual(t.loads, ["webgpu"]);
  opened.made.free();
  opened.pkg.free();

  // 2. The WebGPU attach fails: its map, session and package are freed, its canvas removed, and the
  // package is read again into the WebGL2 module, which draws on a fresh canvas.
  attaches = { webgpu: rejects, webgl2: draws };
  t = fresh();
  opened = await openMapWithFallback({ modules: t.modules, blob, makeCanvas: t.makeCanvas, create: t.create });
  assert.equal(opened.backend, "webgl2");
  assert.deepEqual(t.loads, ["webgpu", "webgl2"]);
  assert.deepEqual(opened.tried, [{ backend: "webgpu", error: "gpu_validation: a pipeline was rejected" }]);
  assert.deepEqual(t.made.map((m) => [m.backend, m.freed]), [["webgpu", 1], ["webgl2", 0]], "the WebGPU map and session are freed once");
  assert.deepEqual(packagesFreed, { webgpu: 1, webgl2: 0 }, "the WebGPU package is freed, the WebGL2 one kept");
  assert.deepEqual(t.canvases.map((c) => c.removed), [true, false], "the WebGPU canvas is removed, the WebGL2 one attached");
  assert.ok(opened.pkg instanceof glue.webgl2.KnzPackage && opened.map instanceof glue.webgl2.KnzMap);
  assert.equal(JSON.parse(opened.pkg.infoJson()).verification.content_hash, "verified", "reopened from the same bytes");
  assert.ok(opened.map.renderFrame(0) > 0, "the map on the WebGL2 module runs");
  opened.made.free();
  opened.pkg.free();

  // 3. No WebGPU adapter: the WebGPU module is not even loaded.
  setAdapter(false);
  t = fresh();
  opened = await openMapWithFallback({ modules: t.modules, blob, makeCanvas: t.makeCanvas, create: t.create });
  assert.equal(opened.backend, "webgl2");
  assert.deepEqual(t.loads, ["webgl2"]);
  opened.made.free();
  opened.pkg.free();

  // 4. Only WebGPU, with no adapter: nothing to fall back to, nothing loaded.
  t = fresh();
  await assert.rejects(openMapWithFallback({ modules: t.modules, blob, makeCanvas: t.makeCanvas, create: t.create, only: "webgpu" }), /^Error: no backend could draw: webgpu: no WebGPU adapter$/);
  assert.deepEqual(t.loads, []);

  // 5. Aborted during the attach: the map is freed (which cancels its attach), then the package and the
  // canvas; no fallback is tried.
  setAdapter(true);
  attaches = { webgpu: waits, webgl2: draws };
  t = fresh();
  const controller = new AbortController();
  const pending = openMapWithFallback({ modules: t.modules, blob, makeCanvas: t.makeCanvas, create: t.create, signal: controller.signal });
  while (!t.canvases.length) await new Promise((resolve) => setTimeout(resolve, 1));
  controller.abort();
  waits.pending();
  assert.deepEqual(await pending, { cancelled: true, tried: [] });
  assert.deepEqual(t.loads, ["webgpu"]);
  assert.deepEqual(t.made.map((m) => m.freed), [1]);
  assert.deepEqual(packagesFreed, { webgpu: 1, webgl2: 0 });
  assert.ok(t.canvases[0].removed);

  // 6. A package that does not open fails the open on the first backend: no other module is tried.
  t = fresh();
  await assert.rejects(openMapWithFallback({ modules: t.modules, blob: new Blob([new Uint8Array(64)]), makeCanvas: t.makeCanvas, create: t.create }), /^Error: not_a_zip/);
  assert.deepEqual(t.loads, ["webgpu"]);

  console.log("wasm loader smoke: ok (WebGPU alone, runtime fallback to WebGL2 with the package reopened, no adapter, abort)");
})().catch((error) => {
  console.error(error);
  process.exit(1);
});
JS

cargo run --quiet -p knz-scene --features testkit --example knz_scene_fixture -- --world-out "$work/world" >/dev/null
wasm-pack build crates/knz-ffi --release --target nodejs --out-dir "$work/transit" -- --no-default-features --features wasm,transit
wasm-pack build crates/knz-ffi --release --target nodejs --out-dir "$work/demo-transit" -- --no-default-features --features wasm,demo-transit

node - "$work/transit/knz_ffi.js" "$work/demo-transit/knz_ffi.js" "$work/pkg/knz_ffi.js" "$work/world" <<'JS'
const assert = require("node:assert/strict");
const { createHash } = require("node:crypto");
const fs = require("node:fs");
const path = require("node:path");
const [released, demo, plain, world] = process.argv.slice(2);

const codeOf = (run) => {
  try {
    run();
  } catch (error) {
    assert.ok(!(error instanceof WebAssembly.RuntimeError), `the core panicked: ${error}`);
    return String(error.message).split(":")[0];
  }
  return "ok";
};
const caller = (object) => (method, payload) => JSON.parse(object.call(method, payload === undefined ? "" : JSON.stringify(payload)));

const A = "synthetic-transit-a";
const B = "synthetic-transit-b";
const ENTRANCE = { node_id: 100 };
const CARS = [412, 431, 432, 433, 434, 411].map((node_id) => ({ node_id }));
const archives = Object.fromEntries([A, B].map((id) => [id, fs.readFileSync(path.join(world, `${id}.knznav`))]));
const calibrations = Object.fromEntries([A, B].map((id) => [id, JSON.parse(fs.readFileSync(path.join(world, `${id}.transit-calibration.v1.json`), "utf8"))]));
const sha256 = (bytes) => createHash("sha256").update(bytes).digest("hex");
const open = (bindings, transit, id) => {
  const pkg = new bindings.KnzPackage(archives[id], "full");
  transit.openPackage(pkg, sha256(archives[id]));
  return pkg;
};

// A module without the feature has none of this.
assert.equal(require(plain).KnzTransit, undefined);

// ---- the demo module ----
let network;
{
  const bindings = require(demo);
  const transit = bindings.KnzTransit.newDemo();
  const call = caller(transit);
  const sessions = {};
  for (const id of [A, B]) {
    const pkg = open(bindings, transit, id);
    sessions[id === A ? "session_a" : "session_b"] = new bindings.KnzSession(pkg);
    assert.deepEqual(call("transit.load", calibrations[id]).rejected, []);
    pkg.free();
  }
  const loaded = call("transit.load", { demo: true });
  network = loaded.network;
  const time = { now_unix_ms: loaded.clock_start_unix_ms, clock_offset_ms: 0, clock_uncertainty_ms: 0 };
  const plan = {
    profile: "step_free", assistance_lead_ms: 0, railway: network.railway, direction: network.services[0].direction,
    a: network.stations[1].id, b: network.stations[2].id, goal: ENTRANCE,
  };

  // transit.offers: two cost tables in, services and cars out
  const price = (side, request) => caller(sessions[side])("route.costs", { ...request, profile: "step_free", now_unix_ms: time.now_unix_ms });
  const costs = { a: price("session_a", { to_each: { from: ENTRANCE, targets: CARS } }), b: price("session_b", { from_each: { origins: CARS, to: ENTRANCE } }) };
  const offers = call("transit.offers", {
    ...time, profile: plan.profile, railway: plan.railway, direction: plan.direction,
    a: { station: plan.a, station_id: A, fence: costs.a.fence, costs: costs.a },
    b: { station: plan.b, station_id: B, fence: costs.b.fence, costs: costs.b },
  });
  assert.deepEqual(offers.offers.map((offer) => offer.key.train_number), ["L2", "L3"]);

  // The tables stay, the lift data behind them ages.
  const lifts = (age_ms, more) => {
    const overlay = { generated_at_unix_ms: time.now_unix_ms - age_ms, valid_until_unix_ms: time.now_unix_ms + 3_600_000 };
    const end = (station, station_id, table) => ({ station, station_id, fence: table.fence, costs: { ...table, stale_overlay: false }, ...(more ?? overlay) });
    const request = { ...time, profile: plan.profile, railway: plan.railway, direction: plan.direction, a: end(plan.a, A, costs.a), b: end(plan.b, B, costs.b) };
    return call("transit.offers", request).lift_status_confirmed;
  };
  assert.deepEqual([lifts(590_000), lifts(610_000), lifts(0, {})], [true, false, false]);

  // journey.*: the host loop of SPEC 8.2
  const shown = [];
  const run = (commands) => {
    for (const queue = [...commands]; queue.length > 0; ) {
      const { id, revision, target, method, payload } = queue.shift();
      const answer = { id, revision };
      if (sessions[target]) {
        try {
          answer.reply = caller(sessions[target])(method, payload);
        } catch (error) {
          assert.ok(!(error instanceof WebAssembly.RuntimeError), `the core panicked: ${error}`);
          const [code, ...message] = error.message.split(": ");
          answer.error = { code, message: message.join(": ") };
        }
      } else {
        shown.push(payload.kind ?? method);
        answer.reply = method === "mount" ? 1 : {};
      }
      queue.push(...call("journey.reply", answer));
    }
  };
  assert.equal(call("journey.state"), null);
  run(call("journey.start", { ...time, plan, from: ENTRANCE, a: { station_id: A }, b: { station_id: B } }));
  assert.ok(shown.includes("choose_service"), shown.join());
  assert.deepEqual(call("journey.state").offers.offers.map((offer) => offer.key.train_number), ["L2", "L3"]);
  run(call("journey.event", { ...time, kind: "choose", service: offers.offers[0].key }));
  const state = call("journey.state");
  assert.equal(state.phase.kind, "walk_to_train");
  const reopened = bindings.KnzTransit.newDemo();
  assert.ok(Array.isArray(caller(reopened)("journey.restore", { ...time, snapshot: state.snapshot, a: {}, b: {} })));
  assert.equal(caller(reopened)("journey.state").phase.kind, "planning", "a journey saved before the ride is planned anew");
  reopened.free();

  // A garbled confirmation never leads to guidance, and a new export does not pull the package from under a journey.
  {
    const broken = bindings.KnzTransit.newDemo();
    const tell = caller(broken);
    const pkg = open(bindings, broken, A);
    tell("transit.load", calibrations[A]);
    tell("transit.load", { demo: true });
    const sent = [];
    const answer = (commands, garble) => {
      for (const queue = [...commands]; queue.length > 0; ) {
        const { id, revision, target, method, payload } = queue.shift();
        sent.push(payload.guidance === true ? "guide" : method);
        let reply = sessions[target] ? caller(sessions[target])(method, payload) : {};
        if (method === garble) reply = "garbage";
        queue.push(...tell("journey.reply", { id, revision, reply }));
      }
    };
    const at_b = { platform_node_id: 411 };
    answer(tell("journey.start", { ...time, plan, from: ENTRANCE, a: { station_id: A }, b: at_b }));
    const renewed = Buffer.concat([archives[A], Buffer.from("2")]);
    renewed[archives[A].length - 2] = 1;
    const update = new bindings.KnzPackage(renewed, "full");
    assert.equal(codeOf(() => broken.openPackage(update, sha256(archives[A]))), "package_hash_mismatch");
    assert.equal(codeOf(() => broken.openPackage(update, sha256(renewed))), "package_in_use");
    answer(tell("journey.event", { ...time, kind: "choose", service: offers.offers[0].key }), "route.plan");
    assert.ok(sent.includes("route.plan") && !sent.includes("guide") && !sent.includes("nav.start"), sent.join());
    assert.deepEqual(tell("journey.state").phase, { kind: "needs_help", reason: "fault" });
    broken.openPackage(update, sha256(renewed));
    for (const object of [update, pkg, broken]) object.free();
  }

  // transit.frame: L2 stands at A, six cars, the chosen one tinted
  let frame;
  for (let s = 380; s <= 418; s++) frame = call("transit.frame", { ...time, now_unix_ms: time.now_unix_ms + (60 + s) * 1000, station_id: A });
  assert.equal(frame.station.cars.length, 6);
  assert.equal(frame.station.animating, false, "a standing train lets the loop sleep");
  assert.deepEqual(frame.station.cars.map((car) => car.highlight), [false, false, false, false, true, false], "car 2 of a train numbered 6 to 1");
  const again = call("transit.frame", { ...time, now_unix_ms: time.now_unix_ms + 478_000, station_id: A });
  assert.deepEqual(again, frame);

  const took = [];
  for (let i = 0; i < 20_000; i++) {
    const payload = JSON.stringify({ ...time, now_unix_ms: time.now_unix_ms + 480_000 + i * 16, station_id: A });
    const start = process.hrtime.bigint();
    transit.call("transit.frame", payload);
    took.push(Number(process.hrtime.bigint() - start) / 1e3);
  }
  took.sort((a, b) => a - b);
  console.log(`transit.frame in wasm: p50 ${took[10_000].toFixed(1)} us, p99 ${took[19_800].toFixed(1)} us (information only; the target is 200 us)`);
}

// ---- the released module ----
{
  const bindings = require(released);
  assert.equal(bindings.KnzTransit.newDemo, undefined, "no released module plays the demo");
  const transit = new bindings.KnzTransit();
  const call = caller(transit);
  assert.equal(codeOf(() => call("transit.load", { demo: true })), "synthetic_refused");
  assert.equal(codeOf(() => call("transit.load", network)), "synthetic_refused");
  assert.equal(codeOf(() => call("transit.load", calibrations[A])), "package_not_open");
  const pkg = open(bindings, transit, A);
  assert.deepEqual(call("transit.load", calibrations[A]).faces, [], "no face with synthetic evidence is used");
  // The same documents as a public source would issue them, for a line of their own.
  const issued = (doc) => JSON.parse(JSON.stringify(doc).replaceAll(":Synthetic.", ":Example."));
  const surveyed = issued(calibrations[A]);
  for (const formation of surveyed.faces[0].formations) Object.assign(formation, { stop_evidence: "field_survey", numbering_evidence: "field_survey" });
  assert.equal(call("transit.load", surveyed).faces.length, 1);
  const relabelled = { ...network, source: { ...network.source, host_tier: "public" } };
  assert.equal(codeOf(() => call("transit.load", relabelled)), "synthetic_refused");
  call("transit.load", issued(relabelled));

  const now = network.service_day_start_unix_ms + 32_400_000;
  const train = { train_number: "L1", direction: network.services[0].direction, from: 0, to: 1, delay_s: 60, cars: null, observed_at_unix_ms: now, valid_until_unix_ms: now + 300_000 };
  const demoLive = { schema: "transit-live.v1", railway: network.railway, live_seq: 7, generated_at_unix_ms: now, upstream: "ok", notices: [], trains: [train] };
  const live = issued(demoLive);
  assert.equal(codeOf(() => call("transit.push_live", demoLive)), "synthetic_refused");
  assert.equal(codeOf(() => call("transit.push_live", { ...demoLive, railway: live.railway })), "synthetic_refused", "a direction of the demo");
  assert.deepEqual(call("transit.frame", { now_unix_ms: now }).world.trains.filter((dot) => dot.status.startsWith("live")), [], "nothing synthetic is drawn");
  assert.deepEqual(call("transit.push_live", live), { accepted: true, live_seq: 7 });
  assert.deepEqual(call("transit.push_live", { ...live, live_seq: 6 }), { accepted: false, live_seq: 7 });
  assert.equal(codeOf(() => transit.call("transit.push_live", JSON.stringify(live).replace('"live_seq":7', '"live_seq":8.0'))), "transit_malformed");
  const frame = call("transit.frame", { now_unix_ms: now, station_id: A });
  assert.equal(frame.world.trains.find((dot) => dot.train_number === "L1").status, "live_matched");
  assert.deepEqual(frame.station, { animating: false, cars: [] });

  // failures are typed errors, not traps
  assert.equal(codeOf(() => transit.call("no.such.method", "")), "unknown_method");
  assert.equal(codeOf(() => transit.call("transit.frame", "{")), "invalid_request");
  assert.equal(codeOf(() => call("journey.event", { now_unix_ms: now, kind: "tick" })), "no_journey");
  assert.equal(codeOf(() => transit.openPackage(pkg, "not a hash")), "invalid_argument");
  for (const wrong of ["0".repeat(64), sha256(archives[B])]) {
    const other = new bindings.KnzPackage(archives[A], "full");
    for (const each of [pkg, other]) assert.equal(codeOf(() => transit.openPackage(each, wrong)), "package_hash_mismatch");
    other.free();
  }
  transit.free();
}
console.log("wasm transit smoke: ok");
JS
