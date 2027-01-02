import assert from 'node:assert/strict';
import { createHash, generateKeyPairSync, sign } from 'node:crypto';
import { existsSync, readFileSync } from 'node:fs';
import test, { type TestContext } from 'node:test';
import type { KnzWasmGlue } from '../../../../crates/knz-ffi/web/knz-web.js';
import { getLicenceEntries, trainCredit } from '../data/aboutContent.ts';
import { STR } from '../i18n/strings.ts';
import { CatalogCache } from '../knznav/cache.ts';
import { CatalogClient } from '../knznav/catalog.ts';
import { canonicalJson } from '../knznav/signing.ts';
import { clock, gatewayText } from '../lib/clock.ts';
import { useJourney } from '../state/journey.ts';
import { timedCall, Transit } from './transit.ts';
import { TransitFeed } from './transitFeed.ts';
import type { WorldMap } from './world.ts';

// The production constructor and pinned synthetic station archives work in both
// release and demo builds. No scripted provider: only fetched inputs drive time.
const root = new URL('../../public/wasm/', import.meta.url);
const bytes = (path: string) => readFileSync(new URL(path, root));
const sha = (data: Uint8Array) => createHash('sha256').update(data).digest('hex');
// The lightweight web unit suite also runs on fresh checkouts before a WASM
// build. With a stamp (including CI), a missing or stale module must fail.
const built = existsSync(new URL('.knz-build-stamp', root));
const wasmTest = built ? test : test.skip;
let glue: KnzWasmGlue;
if (built) {
  const stamp = JSON.parse(bytes('.knz-build-stamp').toString());
  const wasm = 'pkg-webgl2/knz_ffi_bg.wasm';
  assert.equal(sha(bytes(wasm)), stamp.files[wasm]);
  glue = await import(new URL('pkg-webgl2/knz_ffi.js', root).href);
  await glue.default({ module_or_path: bytes(wasm) });
}
const { privateKey, publicKey } = generateKeyPairSync('ed25519');
const pin = Buffer.from(publicKey.export({ format: 'jwk' }).x!, 'base64url');
function signed(doc: object, domain = 'stanavi.transit.v1\n') {
  const value = sign(null, Buffer.from(domain + canonicalJson(doc)), privateKey).toString('hex');
  return JSON.stringify({ transit: doc, signature: { algorithm: 'ed25519', key_id: sha(pin).slice(0, 16), value } });
}

const base = 'https://fixture.invalid/cdn/transit/';
const T = Date.parse('2030-01-01T00:00:00Z');
const day = '2030-01-01';
const railway = 'Paper.Rainbow';
const direction = 'Paper.East';
const attribution_id = 'toei';
const index = { schema: 'transit-index.v1', railways: [{ slug: 'rainbow', railway, service_dates: [day], attribution_id }] };
const network = {
  schema: 'transit-network.v1', railway, service_date: day, service_day_start_unix_ms: T - 32_400_000,
  valid_until_unix_ms: T + 7_200_000, source: { host_tier: 'public', issued: day, attribution_id },
  geometry: { kind: 'station_to_station', polyline_e7: null },
  stations: ['Prev', 'A', 'B'].map((id, i) => ({ id, name: { ja: id }, lon_e7: 1500000000 + i * 100000, lat_e7: 300000000 })),
  services: [{ train_number: 'L1', direction, train_type: { ja: '紙' }, destination: { ja: 'B' }, cars: null, reverses_after: [],
    stops: [[0, null, 32070], [1, 32670, 32700], [2, 33000, null]] }],
};
const live = {
  schema: 'transit-live.v1', railway, live_seq: 77, generated_at_unix_ms: T, upstream: 'ok', notices: [],
  trains: [{ train_number: 'L1', direction, from: 0, to: null, delay_s: 330, cars: null,
    observed_at_unix_ms: T, valid_until_unix_ms: T + 300_000 }],
};
const fence = { package_generation: 1, overlay_revision: 0 };
const end = (station: string) => ({ station, fence, costs: { fence, stale_overlay: false,
  rows: [{ node_id: 411, cost: { distance_m: 42, duration_s: 42 } }] } });
const query = { profile: 'step_free', railway, direction, a: end('A'), b: end('B') };
const networkPath = `network/rainbow/${day}.json`;
const livePath = 'live/rainbow.json';
const stations = (built ? ['a', 'b'] : []).map(s => {
  const stationId = `synthetic-transit-${s}`;
  const blob = new Blob([bytes(`world/${stationId}.knznav`)]);
  const doc = JSON.parse(bytes(`world/${stationId}.transit-calibration.v1.json`).toString());
  Object.assign(doc.faces[0], { railway, station: s.toUpperCase(), rail_directions: [direction] });
  Object.assign(doc.faces[0].formations[0], { stop_evidence: 'field_survey', numbering_evidence: 'operator_diagram' });
  return { stationId, sha256: doc.package_sha256, indoor: true, doc, blob, path: `calibration/${doc.package_sha256}.json` };
});

function fixture(t: TestContext, skew = 0) {
  let now = T + 500 + skew;
  let offline = false;
  const cache = new CatalogCache([pin.toString('hex')]);
  const engine = new glue.KnzTransit!();
  const feed = new TransitFeed({ base, cache }, engine);
  const responses = new Map([['index.json', JSON.stringify(index)], [networkPath, signed(network)], [livePath, JSON.stringify(live)]]);
  for (const s of stations) responses.set(s.path, signed(s.doc));
  const requests: string[] = [];
  clock.live();
  t.mock.method(Date, 'now', () => now);
  t.mock.method(globalThis, 'fetch', async (url: string, init: RequestInit) => {
    if (offline) throw new TypeError('offline');
    if (!url.startsWith(base) || init.cache !== 'no-store' || init.redirect !== 'error') throw new Error('Unexpected transport');
    const path = url.slice(base.length);
    requests.push(path);
    const body = responses.get(path);
    if (!body) throw new Error('Missing fixture');
    return new Response(body, { headers: path === livePath ? { Date: new Date(now - skew).toUTCString() } : {} });
  });
  t.after(() => { feed.dispose(); engine.free(); clock.live(); });
  return { cache, engine, feed, requests, responses, advance: (ms: number) => { now += ms; }, offline: () => { offline = true; },
    offers: () => JSON.parse(timedCall(engine, 'transit.offers', query)) };
}

for (const [name, skew] of [['slow_clock_90s', -90_000], ['fast_clock_90s', 90_000]] as const) {
  wasmTest(name, async t => {
    const f = fixture(t, skew);
    await f.feed.poll();
    assert.deepEqual(f.requests.sort(), ['index.json', livePath, networkPath].sort());
    assert.equal(clock.time().clock_offset_ms, -skew);
    assert.equal(clock.time().clock_uncertainty_ms, 500);
    assert.equal(clock.now(), T + 500);
    const actual = f.offers();
    assert.equal(actual.offers.length, 1);
    assert.equal(actual.offers[0].live, 'live_matched');
    assert.equal(actual.check_station_clock, false);
    f.advance(-skew);
    clock.live(0, 500);
    assert.deepEqual(f.offers(), actual);
  });
}

test('uncalibrated, midpoint, stale after an hour, and exact demo time', t => {
  let now = T + 500;
  t.mock.method(Date, 'now', () => now);
  t.after(() => clock.live());
  clock.live();
  const check = () => {
    assert.equal(clock.time().clock_uncertainty_ms, 120_000);
    assert.equal(clock.needsStationClockCheck, true);
    assert.match(STR.journeyCheckClock.en, /check the station clock/i);
  };
  check();
  clock.sample(new Date(T).toUTCString(), T + 300, T + 500);
  assert.equal(clock.time().clock_offset_ms, 100);
  assert.equal(clock.time().clock_uncertainty_ms, 600);
  now += 3_600_000;
  assert.equal(clock.needsStationClockCheck, false);
  now += 1;
  clock.sample('bad date', T, T);
  check();
  clock.demo(T);
  clock.sample(new Date(T).toUTCString(), T - 1000, T);
  clock.advance(7_200_000);
  assert.equal(clock.needsStationClockCheck, false);
  assert.equal(clock.time().clock_uncertainty_ms, 0);
  assert.equal(clock.time().clock_offset_ms, 0);
});

wasmTest('151 s offline: Rust drops the observed bound and delay, not lift freshness', async t => {
  const f = fixture(t);
  assert.equal(f.offers().check_station_clock, true);
  const writes = t.mock.method(f.cache['store'], 'write');
  await f.feed.poll();
  assert.equal(f.feed.attribution(railway), attribution_id);
  assert.equal(f.offers().lift_status_confirmed, false);
  const initial = f.offers().offers[0];
  // The wire exposes the effect of observed_bound through cutoff, not a separate field.
  // 600 s to A × .85 − 60 = 450 s, vs. only 300 s on the timetable.
  assert.equal(initial.catch.cutoff, T + 450_000 - 75_000 - 500);
  f.offline();
  f.advance(60_000);
  await f.feed.poll();
  assert.equal(f.offers().offers[0].live, 'live_aging');
  f.advance(91_000);
  const fallback = f.offers().offers[0];
  assert.equal(fallback.live, 'timetable_fallback');
  assert.equal(fallback.delay_s, null);
  assert.equal(fallback.estimated_departure_a, fallback.scheduled_departure_a);
  assert.equal(fallback.catch.cutoff, T + 300_000 - 75_000 - 500);
  assert.equal(STR.journeyScheduled.en.toLowerCase(), 'scheduled');
  assert.equal(f.offers().lift_status_confirmed, false);
  assert.deepEqual(writes.mock.calls.map(c => JSON.parse(c.arguments[0])[0]).sort(), ['network', 'transit-index']);
  assert.doesNotMatch(JSON.stringify(writes.mock.calls.map(c => c.arguments)), /live_seq|transit-live/);
  const cold = new glue.KnzTransit!();
  const restarted = new TransitFeed({ base, cache: f.cache }, cold);
  t.after(() => { restarted.dispose(); cold.free(); });
  await restarted.poll();
  assert.deepEqual(JSON.parse(timedCall(cold, 'transit.offers', query)), f.offers());
  f.advance(3_600_001);
  assert.equal(f.offers().check_station_clock, true);
  f.advance(network.valid_until_unix_ms - clock.now());
  assert.equal(await f.cache.transit({ railway, serviceDate: day }), undefined);
  assert.equal(f.offers().status, 'unavailable');
});

wasmTest('bad domain and tampered sidecars never reach the engine; calibration bound to package is usable offline', async t => {
  const f = fixture(t);
  const station = stations[0];
  const pkg = new glue.KnzPackage(new Uint8Array(await station.blob.arrayBuffer()), 'full');
  t.after(() => pkg.free());
  f.engine.openPackage(pkg, station.sha256);
  for (const domain of ['stanavi.catalog.v1\n', 'stanavi.transit.v1\n']) {
    const corrupt = (doc: object) => signed(doc, domain).replace('Paper.Rainbow', 'Paper.Forged');
    const wrong = (doc: object) => domain.startsWith('stanavi.catalog') ? signed(doc, domain) : corrupt(doc);
    f.responses.set(networkPath, wrong(network));
    f.responses.set(station.path, wrong(station.doc));
    await f.feed.poll();
    assert.equal(f.offers().status, 'unavailable');
    assert.equal(await f.cache.transit({ railway, serviceDate: day }), undefined);
    await assert.rejects(f.feed.calibration(station), /Bad signature/);
  }
  f.responses.set(station.path, signed(station.doc));
  const faces = await f.feed.calibration(station);
  assert.equal(faces.length, 1);
  f.offline();
  assert.deepEqual(await f.feed.calibration(station), faces);
});

wasmTest('real remote journey uses the gateway clock, no simulated overlay or scrub, and ages on ticks', async t => {
  const f = fixture(t, 90_000);
  const assets = {
    stations: new Map(stations.map(s => [s.stationId, s])), transitGateway: { base, cache: f.cache },
    load: async (id: string) => stations.find(s => s.stationId === id)!.blob,
  };
  const world = { assets, state: { level: 1 }, map: { setRailFrame: () => true }, enterJourney() {},
    info: () => ({ exits: [{ node_id: 100 }] }) } as unknown as WorldMap;
  const host = new Transit(glue, new glue.KnzTransit!(), world, () => {});
  t.after(() => host.dispose());
  await host.plan(stations[0].stationId, stations[1].stationId, 'step_free');
  const current = useJourney.getState;
  assert.equal(current().error, false);
  assert.equal(current().attributionId, 'toei');
  assert.equal(current().simulated, false);
  assert.equal(current().state?.offers?.offers[0]?.live, 'live_matched');
  assert.deepEqual(current().state?.unconfirmed_lifts, ['a', 'b']);
  f.offline();
  f.advance(151_000);
  await host.event('tick');
  const offers = current().state!.offers!;
  assert.equal([...offers.offers, ...offers.too_tight][0].live, 'timetable_fallback');
  assert.deepEqual(current().state?.unconfirmed_lifts, ['a', 'b']);
});

test('train-list markup shows the clock warning, scheduled fallback and Toei notice', async t => {
  const { createServer } = await import('vite');
  const { createElement } = await import('react');
  const { renderToStaticMarkup } = await import('react-dom/server');
  const vite = await createServer({ logLevel: 'error', server: { middlewareMode: true, hmr: false }, optimizeDeps: { noDiscovery: true } });
  t.after(() => vite.close());
  const { JourneyPlanSheet } = await vite.ssrLoadModule('/src/components/sheets/JourneyPlanSheet.tsx');
  const { useApp } = await vite.ssrLoadModule('/src/state/store.ts');
  const { useStationPair } = await vite.ssrLoadModule('/src/state/world.ts');
  const { useJourney: journey } = await vite.ssrLoadModule('/src/state/journey.ts');
  const { knzRuntime } = await vite.ssrLoadModule('/src/wasm/runtime.ts');
  knzRuntime.world = { transit: {}, info: () => ({ name: { ja: 'A' }, exits: [{ name: { ja: 'X' } }] }) };
  Object.assign(useApp.getInitialState(), { lang: 'en' });
  Object.assign(useStationPair.getInitialState(), { from: 'a', to: 'b' });
  const row = { key: { railway, service_date: day, train_number: 'L1' }, estimated_departure_a: T,
    live: 'timetable_fallback', car: { advice: {} }, catch: { catchable: true, slack_ms: 5000 } };
  const mirror = { needsStationClockCheck: true, attributionId: attribution_id, simulated: false,
    trains: [{ railway, train_number: 'L1', observed_at_unix_ms: T }],
    state: { phase: { kind: 'planning' }, snapshot: { plan: query }, unconfirmed_lifts: [], offers: { offers: [row], too_tight: [] } } };
  Object.assign(journey.getInitialState(), mirror);
  const html = renderToStaticMarkup(createElement(JourneyPlanSheet));
  for (const label of [STR.journeyCheckClock.en, STR.journeyScheduled.en, STR.toeiCredit.en]) assert.ok(html.includes(label), `Missing ${label} in ${html}`);
  assert.ok(!html.includes(STR.journeyCredit.en));
});

test('train list and licences credit the processed data in every language', () => {
  for (const lang of ['ja', 'en', 'zh-Hant', 'zh-Hans', 'ko'] as const) {
    const credit = trainCredit(lang, false, attribution_id)!;
    assert.match(credit, /東京都交通局・公共交通オープンデータ協議会/);
    assert.match(credit, /CC BY 4.0/);
    assert.equal(trainCredit(lang, false, 'synthetic'), undefined);
    assert.equal(trainCredit(lang, true), STR.journeyCredit[lang]);
    const notices = getLicenceEntries(lang).map(e => e.notice);
    assert.ok(notices.includes(credit));
    assert.ok(notices.some(n => n.includes('N02-24') && n.includes('CC BY 4.0')));
  }
});

wasmTest('index cannot direct requests to a different host and cached Date is ignored', async t => {
  const f = fixture(t);
  f.responses.set('index.json', JSON.stringify(index).replace('rainbow', '../other'));
  await f.feed.poll();
  assert.deepEqual(f.requests, ['index.json']);
  assert.throws(() => new CatalogClient('https://api.odpt.org/cdn/catalog.json', []), /gateway/);
  clock.live();
  t.mock.method(globalThis, 'fetch', async () => new Response('{}', { headers: { Date: new Date(T).toUTCString(), Age: '60' } }));
  await gatewayText(base + 'index.json');
  assert.equal(clock.needsStationClockCheck, true);
});
