// Run after build-wasm. Use the real Rust world, archive reader, session, search,
// camera, epochs and frame loop. Only the browser surface and rAF are fakes.
import assert from 'node:assert/strict';
import { createHash, generateKeyPairSync, sign } from 'node:crypto';
import { readFileSync, readdirSync } from 'node:fs';
import { setImmediate } from 'node:timers/promises';
import type { KnzWasmGlue, WasmBackend } from '../../../crates/knz-ffi/web/knz-web.js';
import type { Station } from '../src/domain/types.ts';
import { CatalogClient } from '../src/knznav/catalog.ts';
import { canonicalJson } from '../src/knznav/signing.ts';
import { KnzWebRuntime } from '../src/wasm/runtime.ts';
import { isStationLink, type WorldAssets, type WorldHit } from '../src/wasm/world.ts';

const root = new URL('../public/wasm/', import.meta.url);
const bytes = (file: string) => readFileSync(new URL(file, root));
const index = bytes('world/world-index.v1.json').toString();
const ids = JSON.parse(index).stations.map((s: { station_id: string }) => s.station_id);
const [a, b] = ids;
const tiles = readdirSync(new URL('world/tiles/15/', root), { recursive: true, encoding: 'utf8' })
  .filter((f) => f.endsWith('.glb')).map((f) => {
    const [x, y] = f.replace('.glb', '').split('/').map(Number);
    return { x, y, read: () => bytes(`world/tiles/15/${f}`) };
  });
let fail = false;
let reads = 0;
const assets: WorldAssets = {
  index, base: bytes('world/world-base.v1.json'), tiles,
  async load(id) {
    reads++;
    if (fail) throw new Error('offline');
    return new Blob([bytes(`world/${id}.knznav`)]);
  },
};
const order: string[] = [];
let failedBackend: WasmBackend | 'all' | null = null;
async function glueFor(backend: WasmBackend) {
  const prefix = `pkg-${backend}/knz_ffi`;
  const glue: KnzWasmGlue = await import(new URL(`${prefix}.js`, root).href);
  await glue.default({ module_or_path: bytes(`${prefix}_bg.wasm`) });
  const create = glue.KnzMap.world;
  glue.KnzMap.world = (json) => {
    order.push(`world:${backend}`);
    const map = create(json);
    map.attach = async () => {
      if (failedBackend === 'all' || failedBackend === backend) throw new Error('device lost');
      return map.describe();
    };
    const mount = map.mount.bind(map);
    map.mount = (pkg, session) => { order.push(`mount:${backend}`); return mount(pkg, session); };
    return map;
  };
  return glue;
}
const gpu = await glueFor('webgpu');
const gl = await glueFor('webgl2');
const modules = { webgpu: async () => gpu, webgl2: async () => gl };
let time = 0;
let frame: FrameRequestCallback | undefined;
Object.defineProperty(globalThis, 'navigator', { value: { gpu: { requestAdapter: async () => ({}) } }, configurable: true });
Object.assign(globalThis, {
  isSecureContext: true,
  location: new URL('http://localhost/?backend=webgpu'),
  fetch: () => assert.fail('unexpected network request'),
  document: { createElement: () => ({ style: {}, addEventListener() {}, remove() {} }) },
  performance: { now: () => time },
  requestAnimationFrame: (cb: FrameRequestCallback) => { frame = cb; return 1; },
  cancelAnimationFrame: () => { frame = undefined; },
});
const advance = async (n = 140) => {
  for (let i = 0; i < n; ++i) {
    const cb = frame;
    frame = undefined;
    cb?.(time += 33);
    await setImmediate();
  }
};
for (const query of ['?bundle=synthetic', '?bundle=test', '?poi=poi-cafe', '?node=100']) {
  assert.ok(isStationLink(new URLSearchParams(query)));
}
assert.ok(!isStationLink(new URLSearchParams('?demo=transit')));
const direct = new KnzWebRuntime({ modules });
assert.ok(await direct.openBlob(new Blob([bytes('synthetic.knznav')]), { source: 'synthetic' }));
assert.equal(direct.world, null);
assert.deepEqual(order.splice(0), ['world:webgpu', 'mount:webgpu']);
direct.dispose();

const runtime = new KnzWebRuntime({ modules, recoveryRetryDelayMs: 0 });
let station: Station | null = null;
let selected = '';
let inside = '';
const host = {
  state() {},
  station(next: Station | null) { station = next; },
  place(id: string) { selected = id; },
  inside(query: string) { inside = query; },
};
const current = (): Station => { assert.ok(station); return station; };
await runtime.startWorld(assets, host);
const world = runtime.world!;
assert.equal(reads, 0);
const nearby = world.search('');
assert.deepEqual(new Set(nearby.map((h) => h.kind !== 'line' && h.station_id)), new Set(ids));
assert.ok(nearby.every((h, i) => h.kind === 'station' && (!i || h.distance_m >= nearby[i - 1].distance_m)));
const find = (query: string, kind: WorldHit['kind'], id?: string) => {
  const hit = world.search(query).find((h) => h.kind === kind && (!id || (h.kind !== 'line' && h.station_id === id)));
  assert.ok(hit, query);
  return hit;
};
const demoA = find('X02', 'station', a);
const demoB = find('Demo B', 'station', b);
const line = find('Demo Line', 'line');
const exit = find('South-West', 'exit', a);
const cafe = find('Cafe Sora', 'facility', a);
assert.equal(world.search('no-such-thing').length, 0);
assert.equal(world.insideStation()?.station_id, a);
world.select(demoB);
assert.ok(world.state.flying);
await advance();
assert.equal(current().meta.id, b);
assert.ok(world.state.tile_count > 0);
assert.ok(runtime.searchPois('Cafe', 'en', new Map(current().pois.map(p => [p.id, p]))).length);
world.select(find('Cafe Sora', 'facility', b));
await advance();
assert.equal(selected, 'poi-cafe');
const route = runtime.sessionCall<{ outcome: string }>('route.plan', {
  from: { node_id: 100 }, to: { poi_id: selected }, profile: 'fastest', now_unix_ms: 1000, guidance: true,
});
assert.equal(route?.outcome, 'route');
const draw = async (n = 120) => {
  // A walking route can use slow pacing. Drive its CPU frames explicitly.
  for (let i = 0; i < n; ++i) {
    world.map.renderFrame(0.033);
    world.sync();
    await setImmediate();
  }
};
for (const [w, h] of [[375, 812], [390, 700], [390, 664], [375, 667]]) {
  world.map.setViewport(w, h, 1, 72, 68, h - 224, 0);
  assert.ok(runtime.frameRoute());
  const span = world.map.cameraSpanM();
  assert.ok(span < 900, `${w}×${h}: ${span} m`);
  await draw(40);
  assert.equal(world.state.station_id, b);
  console.log(`check-world: ${w}×${h} Cafe Sora route span ${span.toFixed(2)} m`);
}
world.setWalking(true);
const zoomTo = async (span: number) => {
  runtime.gesture(153.5, 148, 0, 0, world.map.cameraSpanM() / span, 0, 0);
  await draw();
};
const epoch = runtime.getRouteEpoch();
const initialReads = reads;
await zoomTo(1100);
assert.equal(world.state.station_id, null);
assert.ok(runtime.hasSession());
assert.equal(current().meta.id, b);
await zoomTo(120);
assert.equal(world.state.station_id, b);
assert.ok(runtime.frameRoute(), 'preview bridge reattached');
assert.equal(runtime.navStart({ mode: 'live', locale: 'en', nowMs: 1000 })?.nav?.phase.kind, 'guiding');
runtime.sessionCall('position.scrub', { progress_m: 15, timestamp_ms: 2000 });
const progress = runtime.navState()?.nav?.progress_m;
assert.ok(progress && progress >= 14);
await draw();
await zoomTo(1100);
assert.equal(world.state.station_id, null);
assert.ok(world.map.cameraSpanM() > 1020);
assert.equal(runtime.navState()?.nav?.progress_m, progress);
await zoomTo(120);
assert.equal(world.state.station_id, b);
assert.equal(runtime.navState()?.nav?.progress_m, progress);
assert.ok(runtime.frameRoute(), 'guidance bridge reattached');
await zoomTo(1100);
world.select(demoA);
await draw();
assert.equal(world.state.station_id, null, 'other station stays a shell');
assert.equal(current().meta.id, b);
runtime.flyTo({ east: 0, north: 0, span_m: 50, follow: true });
await draw();
assert.equal(world.state.station_id, b, 'recenter returns to the retained station');
assert.equal(runtime.navState()?.nav?.phase.kind, 'guiding');
assert.equal(runtime.navState()?.nav?.progress_m, progress);
assert.equal(runtime.getRouteEpoch(), epoch);
assert.equal(reads, initialReads, 'no replacement session or package on zoom');
runtime.navEnd(3000);
runtime.clearRoute();
world.setWalking(false);
world.map.setViewport(390, 844, 1, 64, 68, 180, 0);
world.select(exit);
await advance();
assert.equal(current().meta.id, a);
assert.equal(selected, 'poi-entrance-sw');
assert.equal(runtime.getView()?.level_id, 'level-1f');
world.select(cafe);
await advance();
assert.equal(selected, 'poi-cafe');
assert.equal(runtime.getView()?.level_id, 'level-2f');
world.select(line);
await advance();
assert.equal(station, null);
assert.equal(world.state.request, null);
assert.equal(runtime.hasSession(), false);
assert.deepEqual(order, ['world:webgpu']);
const label = world.labels().find(l => l.station_id === b)!;
assert.ok(label);
fail = true;
world.pick(label.x_pt, label.y_pt);
await advance();
assert.equal(world.state.retry_station_id, b);
assert.equal(runtime.hasSession(), false);
fail = false;
runtime.setReducedMotion(true);
world.retry();
await advance(10);
assert.equal(current().meta.id, b);
world.select(demoA, 'no-such-thing');
await advance(10);
assert.equal(inside, 'no-such-thing');
assert.equal(current().meta.id, a);
assert.ok(!world.state.flying, 'reduced motion jump completed');
runtime.setReducedMotion(false);
world.select(demoB);
await advance(1);
assert.ok(world.state.flying);
await runtime.recover();
assert.equal(runtime.world?.state.target, b);
failedBackend = 'webgpu';
await runtime.recover();
assert.equal(runtime.getBackend(), 'webgl2');
assert.deepEqual(order.slice(-2), ['world:webgl2', 'mount:webgl2']);
await advance();
assert.equal(current().meta.id, b);
runtime.dispose();
failedBackend = 'all';
const flat = new KnzWebRuntime({ modules });
let resolveLate!: (blob: Blob) => void;
const late = new Promise<Blob>(resolve => { resolveLate = resolve; });
let requested: AbortSignal | undefined;
// A cold start can retry a mixed CDN pair. A later stale edge must still provide
// the real Rust map with the saved, verified station directory.
const { privateKey, publicKey } = generateKeyPairSync('ed25519');
const pin = Buffer.from(publicKey.export({ format: 'jwk' }).x!, 'base64url');
const key_id = createHash('sha256').update(pin).digest('hex').slice(0, 16);
function signed(member: 'catalog' | 'world_index', doc: object) {
  const prefix = member === 'catalog' ? 'stanavi.catalog.v1\n' : 'stanavi.world.v1\n';
  const value = sign(null, Buffer.from(prefix + canonicalJson(doc)), privateKey).toString('hex');
  return JSON.stringify({ [member]: doc, signature: { algorithm: 'ed25519', key_id, value } });
}
const catalogUrl = 'https://synthetic.invalid/catalog.json';
const client = new CatalogClient(catalogUrl, [pin.toString('hex')]);
const doc = JSON.parse(index);
const catalog = signed('catalog', { schema_version: 1, generated_at: doc.catalog_generated_at,
  stations: [a, b].map(station_id => ({ station_id, overlay_url: 'overlay.json',
    package: { url: `${station_id}.knznav`, sha256: '00'.repeat(32), size_bytes: 10_000_000 } })),
});
const stale = signed('world_index', { ...doc, catalog_generated_at: '2029-01-01T00:00:00Z', stations: [] });
let edge = stale;
const noNetwork = globalThis.fetch;
globalThis.fetch = async url => new Response(url === catalogUrl ? catalog : edge);
await assert.rejects(client.refresh(), /generations differ/);
edge = signed('world_index', doc);
await client.refresh();
edge = stale;
const recovered = await client.refresh();
const transitRequests: string[] = [];
globalThis.fetch = async url => {
  transitRequests.push(String(url));
  throw new TypeError('transit offline');
};
await flat.startWorld({ ...recovered, load(id, options) {
  if (id !== b) return assets.load(id);
  requested = options?.signal;
  options?.onProgress?.({ loadedBytes: 5_000_000, totalBytes: 10_000_000, fraction: 0.5 });
  return late;
} }, host);
assert.equal(flat.world?.flat, true);
assert.equal(flat.world?.search('').length, ids.length);
flat.world!.select(demoB);
await advance();
assert.ok(requested);
assert.equal(flat.world?.state.progress?.fraction, 0.5);
assert.equal(flat.world?.state.flying, false, 'the camera did not wait for a package');
flat.world!.select(demoA);
assert.equal(requested.aborted, true, 'switching targets aborts the old download');
await advance();
assert.equal(flat.world?.state.progress, undefined);
assert.equal(current().meta.id, a, 'flat list still works');
resolveLate(await assets.load(b));
await advance(2);
assert.equal(flat.world?.state.station_id, a, 'superseded result discarded');
flat.dispose();
globalThis.fetch = noNetwork;
assert.deepEqual(transitRequests, ['https://synthetic.invalid/transit/index.json']);
const sheet = (name: string) => readFileSync(new URL(`../src/components/sheets/${name}.tsx`, import.meta.url), 'utf8');
for (const key of ['ArrowDown', 'ArrowUp', 'Escape', 'Enter', 'aria-controls', 'aria-label']) assert.ok(sheet('SheetSearchBar').includes(key));
assert.match(sheet('SearchSheet'), /role="list"/);
assert.match(sheet('HomeSheet'), /aria-pressed/);
assert.match(readFileSync(new URL('../src/App.tsx', import.meta.url), 'utf8'), /onClick=\{startWorld\}>\{t\('worldRetry'\)\}/);
console.log('check-world: offline start, direct links, all search kinds, pick, epochs, retry, reduced motion, GPU recovery, flat access and keyboard contracts passed');
