import assert from 'node:assert/strict';
import { createHash, generateKeyPairSync, sign } from 'node:crypto';
import test from 'node:test';
import { clock } from '../lib/clock.ts';
import { CatalogCache, downloadPolicy, type Progress } from './cache.ts';
import { CatalogClient } from './catalog.ts';
import { canonicalJson, verifyEnvelope } from './signing.ts';

const sha = (bytes: Uint8Array) => createHash('sha256').update(bytes).digest('hex');
const { privateKey, publicKey } = generateKeyPairSync('ed25519');
const raw = Buffer.from(publicKey.export({ format: 'jwk' }).x!, 'base64url');
const pins = [raw.toString('hex')];
const domains = { catalog: 'stanavi.catalog.v1\n', world_index: 'stanavi.world.v1\n', transit: 'stanavi.transit.v1\n' };
function signed(member: keyof typeof domains, document: object) {
  // Independent serializer for the fixture's ASCII keys (including nested objects).
  const keys = new Set<string>();
  JSON.stringify(document, (key, value) => { keys.add(key); return value; });
  const message = Buffer.from(domains[member] + JSON.stringify(document, [...keys].sort()));
  const value = sign(null, message, privateKey).toString('hex');
  return JSON.stringify({ [member]: document, signature: { algorithm: 'ed25519', key_id: sha(raw).slice(0, 16), value } }, null, 2);
}

test('gateway canonical JSON: integer tokens, escapes, numeric keys and Rust Unicode order', async () => {
  assert.equal(canonicalJson({ b: [1, { z: null, a: 'é\n"' }], a: -5, c: true }), '{"a":-5,"b":[1,{"a":"é\\n\\"","z":null}],"c":true}');
  assert.equal(canonicalJson({ '2': 2, '10': 10, '𐀀': 3, '\ue000': 4 }), '{"10":10,"2":2,"\ue000":4,"𐀀":3}');
  assert.throws(() => canonicalJson({ xy: [0.5] }), /integer/);
  assert.throws(() => canonicalJson(Number.MAX_SAFE_INTEGER + 1), /integer/);
  const envelope = signed('catalog', { xy: [1], name: '架空 "1.0" 1e0' });
  await verifyEnvelope('catalog', envelope, pins);
  for (const number of ['1.0', '1e0', '1.0000000000000000001', '0.5']) {
    await assert.rejects(verifyEnvelope('catalog', envelope.replace(/\[\s+1/, '[' + number), pins), /integer/);
  }
});

test('all domains require pinned Ed25519, even after renaming a valid signed member', async () => {
  const members = Object.keys(domains) as (keyof typeof domains)[];
  const document = { station_id: 'alpha', coords: [123, -456] };
  for (const member of members) {
    const text = signed(member, document);
    assert.deepEqual(await verifyEnvelope(member, text, pins), document);
    for (const other of members.filter(k => k !== member)) {
      await assert.rejects(verifyEnvelope(other, text, pins), /Malformed/);
      await assert.rejects(verifyEnvelope(other, text.replace(`"${member}"`, `"${other}"`), pins), /Bad signature/);
    }
    await assert.rejects(verifyEnvelope(member, text.replace('123,', '124,'), pins), /Bad signature/);
    await assert.rejects(verifyEnvelope(member, text.replace('ed25519', 'none'), pins), /algorithm/);
    await assert.rejects(verifyEnvelope(member, text, ['00'.repeat(32)]), /Unknown/);
    await assert.rejects(verifyEnvelope(member, JSON.stringify({ [member]: document }), pins), /Malformed/);
  }
});

const bytes = Uint8Array.of(1, 2, 3, 4);
const url = 'https://synthetic.invalid/cdn/catalog.json';
const pkg = {
  stationId: 'alpha', sha256: sha(bytes), sizeBytes: bytes.length,
  packageUrl: 'https://synthetic.invalid/cdn/p/a.knznav', overlayUrl: 'https://synthetic.invalid/cdn/o/a.json',
};
const earlier = '2030-01-01T00:00:00Z';
const later = '2030-01-01T00:00:00.001Z';
function catalog(generated_at: string, ids = ['alpha', 'beta']) {
  const stations = ids.map(station_id => ({ station_id, overlay_url: 'o/a.json', package: { url: 'p/a.knznav', sha256: pkg.sha256, size_bytes: 4 } }));
  return signed('catalog', { schema_version: 1, generated_at, stations });
}
function world(catalog_generated_at: string, ids = ['beta', 'alpha', 'dot']) {
  const stations = ids.map(station_id => ({ station_id, indoor: station_id !== 'dot', exits: [{ node_id: 100 }] }));
  return signed('world_index', { schema: 'world-index.v1', catalog_generated_at, lines: [], stations });
}

test('catalog and world-index each provide independent gateway Date samples', async t => {
  const now = Date.parse(earlier);
  t.mock.method(Date, 'now', () => now - 89_500);
  t.after(() => clock.live());
  let sampleCatalog = true;
  t.mock.method(globalThis, 'fetch', async (input: string) => new Response(input === url ? catalog(earlier) : world(earlier), {
    headers: (input === url) === sampleCatalog ? { Date: new Date(now).toUTCString() } : {},
  }));
  for (sampleCatalog of [true, false]) {
    clock.live();
    await new CatalogClient(url, pins).refresh();
    assert.equal(clock.time().clock_offset_ms, 90_000);
    assert.equal(clock.time().clock_uncertainty_ms, 500);
  }
});

test('first startup reports a mixed edge response without caching it, then succeeds on retry', async t => {
  const client = new CatalogClient(url, pins);
  const directory = catalog(later);
  let index = world(earlier);
  t.mock.method(globalThis, 'fetch', async (input: string) => new Response(input === url ? directory : index));
  await assert.rejects(client.refresh(), /generations differ/);
  assert.equal(await client.cache.release(url), undefined);
  index = world(later);
  assert.equal((await client.refresh()).stations.get('alpha')?.indoor, true);
  assert.equal((await client.cache.release(url))?.generatedMs, Date.parse(later));
});

test('refresh joins by id, withdraws missing publications and keeps the newest verified release across stale edges', async t => {
  let directory = catalog(earlier);
  let index = world(earlier);
  let offline = false;
  t.mock.method(globalThis, 'fetch', async (input: string) => {
    if (offline) throw new TypeError('offline');
    if (input === url) return new Response(directory);
    if (input === pkg.packageUrl) return new Response(bytes);
    assert.equal(input, 'https://synthetic.invalid/cdn/world/index.json');
    return new Response(index);
  });
  const client = new CatalogClient(url, pins);
  const first = await client.refresh();
  assert.deepEqual(first.stations.get('alpha'), { ...pkg, indoor: true, cached: false });
  assert.deepEqual(first.stations.get('dot'), { stationId: 'dot', indoor: false });
  await first.load('alpha');
  offline = true;
  const saved = await client.refresh();
  assert.deepEqual(saved.stations.get('alpha'), { ...pkg, indoor: true, cached: true });
  assert.equal((await saved.load('alpha')).size, 4);
  offline = false;
  directory = catalog(later, ['beta']);
  assert.equal((await client.refresh()).index, first.index);
  assert.equal((await client.cache.release(url))?.generatedMs, Date.parse(earlier));
  index = world(later, ['alpha']);
  const next = await client.refresh();
  assert.deepEqual(next.withdrawn, new Set(['alpha', 'beta']));
  assert.equal(next.stations.get('alpha')?.indoor, false);
  assert.equal(next.stations.has('beta'), false);
  assert.deepEqual(JSON.parse(next.index).stations[0].exits, []);
  await assert.rejects(first.load('alpha'), /unavailable/);
  await assert.rejects(next.load('alpha'), /unavailable/);
  await assert.rejects(next.load('beta'), /unavailable/);
  const newest = structuredClone(await client.cache.release(url));
  assert.ok(newest);
  assert.equal(newest.generatedMs, Date.parse(later));
  // Simulate a new tab: only the persistent release, no in-process generation yet.
  const returning = new CatalogClient(url, pins);
  await returning.cache.accept(url, newest);
  directory = catalog(earlier);
  index = world(earlier);
  assert.equal((await returning.refresh()).index, next.index);
  assert.deepEqual(await returning.cache.release(url), newest);
  for ([directory, index] of [
    [catalog(later), world(earlier)],
    [catalog(earlier), world(earlier)],
    [catalog(later).replace('p/a.knznav', 'p/b.knznav'), world(later)],
    [catalog(later), '{'],
  ]) {
    const fallback = await client.refresh();
    assert.equal(fallback.index, next.index);
    await assert.rejects(fallback.load('alpha'), /unavailable/);
    assert.deepEqual(await client.cache.release(url), newest);
  }
  offline = true;
  assert.equal((await client.refresh()).stations.get('alpha')?.indoor, false);
  await assert.rejects(client.refresh(AbortSignal.abort()), { name: 'AbortError' });
  // A stored pair is not trusted just because the client once accepted it.
  t.mock.method(client.cache, 'release', async () => ({ ...newest, world: newest.world.replace('alpha', 'gamma') }));
  await assert.rejects(client.refresh(), /Bad signature/);
});

test('exact stream progress, cache hit and station + digest isolation', async t => {
  const cache = new CatalogCache(pins);
  const network = t.mock.method(globalThis, 'fetch', async () => new Response(new ReadableStream({
    start(c) { c.enqueue(bytes.slice(0, 1)); c.enqueue(bytes.slice(1)); c.close(); },
  })));
  const progress: Progress[] = [];
  await assert.rejects(cache.openPackage(pkg, { cachedOnly: true }), /no longer cached/);
  const blob = await cache.openPackage(pkg, { onProgress: p => progress.push(p) });
  assert.deepEqual(new Uint8Array(await blob.arrayBuffer()), bytes);
  assert.deepEqual(progress, [
    { loadedBytes: 1, totalBytes: 4, fraction: 0.25 }, { loadedBytes: 4, totalBytes: 4, fraction: 1 },
  ]);
  assert.equal((await cache.openPackage(pkg)).size, 4);
  assert.equal(network.mock.callCount(), 1);
  assert.equal(await cache.hasPackage({ ...pkg, stationId: 'beta' }), false);
  assert.equal(await cache.hasPackage({ ...pkg, sha256: '00'.repeat(32) }), false);
});

test('never cache a truncated, oversized, corrupt or cancelled download', async t => {
  const cache = new CatalogCache(pins);
  for (const [body, reason] of [[bytes.slice(1), /Truncated/], [new Uint8Array(5), /exceeds/], [new Uint8Array(4), /SHA-256/]] as const) {
    t.mock.method(globalThis, 'fetch', async () => new Response(body));
    await assert.rejects(cache.openPackage(pkg), reason);
    assert.equal(await cache.hasPackage(pkg), false);
    t.mock.restoreAll();
  }
  const controller = new AbortController();
  let cancelled = false;
  t.mock.method(globalThis, 'fetch', async (_: string, init: RequestInit) => {
    assert.equal(init.signal, controller.signal);
    return new Response(new ReadableStream({ start(c) { c.enqueue(bytes.slice(0, 2)); }, cancel() { cancelled = true; } }));
  });
  await assert.rejects(cache.openPackage(pkg, { signal: controller.signal, onProgress: () => controller.abort() }), { name: 'AbortError' });
  assert.ok(cancelled);
  assert.equal(await cache.hasPackage(pkg), false);
});

test('only small unmetered zoom downloads are implicit', () => {
  const cellular = { type: 'cellular' }, wifi = { type: 'wifi' };
  for (const trigger of ['search', 'tap'] as const) assert.equal(downloadPolicy(trigger, false, 20_000_000, cellular).needsConfirmation, false);
  assert.equal(downloadPolicy('zoom', true, 20_000_000, cellular).needsConfirmation, false);
  assert.equal(downloadPolicy('zoom', false, 9_999_999, wifi).needsConfirmation, false);
  assert.deepEqual(downloadPolicy('zoom', false, 10_000_000, wifi), { needsConfirmation: true, sizeBytes: 10_000_000 });
  for (const connection of [cellular, { ...wifi, saveData: true }, { type: 'unknown' }]) {
    assert.equal(downloadPolicy('zoom', false, 1, connection).needsConfirmation, true);
  }
});

test('only signed static transit sidecars: package binding, network expiry and live rejection', async () => {
  const cache = new CatalogCache(pins);
  const calibration = { schema: 'transit-calibration.v1', station_id: 'alpha', package_sha256: pkg.sha256 };
  await cache.transit(pkg, signed('transit', calibration));
  assert.deepEqual(await cache.transit(pkg), calibration);
  const changed = { ...pkg, sha256: '00'.repeat(32) };
  assert.equal(await cache.transit(changed), undefined);
  await assert.rejects(cache.transit(changed, signed('transit', calibration)), /does not match/);
  clock.demo(1000);
  try {
    const service = { railway: 'test', serviceDate: '2030-01-01' };
    const network = { schema: 'transit-network.v1', railway: 'test', service_date: service.serviceDate, valid_until_unix_ms: 1001 };
    await cache.transit(service, signed('transit', network));
    await assert.rejects(cache.transit(service, signed('transit', { ...network, schema: 'transit-live.v1' })), /does not match/);
    assert.deepEqual(await cache.transit(service), network);
    clock.advance(1);
    assert.equal(await cache.transit(service), undefined);
    clock.demo(1000);
    assert.equal(await cache.transit(service), undefined);
  } finally { clock.live(); }
});
