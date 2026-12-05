#!/usr/bin/env sh
# Builds the wasm-bindgen surface for Node and drives it end to end against
# the synthetic demo station: info, search, routing under every profile, the
# one-tap detour, the step-free refusal, zero-copy mesh ranges and a staged
# package swap. A panic inside the core would surface as a WebAssembly
# RuntimeError; any of those fails the run.
#
#   crates/knz-ffi/wasm-smoke.sh
#
# Needs wasm-pack, the wasm32-unknown-unknown target and node. Everything is
# built into a temporary directory; nothing is left in the source tree.
set -eu

cd "$(dirname "$0")/../.."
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

assert.equal(knzAbiVersion(), 1);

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
  assert.equal(byteLen, pkg.glbLen(path));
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

console.log(`wasm smoke: ok (${meshes.length} mesh ranges, ${info.counts.nodes} nodes)`);
JS
