/**
 * Rust Wasm Core + Web Adapter verification check. Run: `npm run test:routing`
 *
 * Verifies against the real compiled Rust wasm modules (`pkg-webgpu` & `pkg-webgl2`)
 * and the synthetic 3D `.knznav` fixture:
 *  1. split backend modules (`compiledBackends` = `['webgpu']` / `['webgl2']`) & chunked `KnzPackageBuilder`
 *  2. station hydration (`buildStationFromPackage`), floor deduplication, locker telemetry & store profiles
 *  3. reachability of every POI from `hereNodeId` via Rust `KnzSession` (`route.plan`)
 *  4. safety contract: step-free routing never leaks stairs/escalators, detours around `ev-b` → `ev-a`,
 *     and returns typed `step_free_blocked_by_outage` when both lifts are out (never stairs)
 *  5. bilingual search (`トイレ`, `といれ`, `toilet`, `locker`, `かいさつ`) via Rust `search.query`
 *  6. headless `KnzMap.withSession` + `FrameReader` labels, `map.pick`, and `position.scrub`
 *  7. UI helpers (`nav.ts`, `derived.ts` comparators, `store.ts` endpoints/swap/package-load guard)
 *  9. walking-time rows equal the route preview (±1 s) and `search.nearest` groups
 * 15. a synthetic place-content sidecar `.zip` joins by exact `poi_id` (`loadSidecar`, `content.*`)
 */
import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import {
  extractLockerPaymentMethods,
  hydrateStationLockers,
  lockerBankStatus,
  synthesizeLockerInfo,
} from '../src/data/lockerTelemetry.ts';
import {
  formatStoreTag,
  matchStoreProfile,
  resolveHeroImageUrl,
  SYNTHETIC_STORE_PROFILES,
} from '../src/data/storePages.ts';
import type { ContentSummary } from '../src/data/placeContent.ts';
import { parseLang, pickL10n, secondaryJa, uiLocale } from '../src/i18n/lang.ts';
import { compareCost, sortPois } from '../src/state/derived.ts';
import { effectiveExplode, explodeMax, floorGroups, offsetRange, offWindow, railEntries, railWindow, stackedLevels, stackStoreys } from '../src/state/floorRail.ts';
import {
  DEMO_SPEED_MULTIPLIERS,
  demoWalkSpeedMps,
  findNextElevatorOutageStep,
  headingToCameraAzimuth,
  levelAtProgress,
  pointAt,
  remainingAtProgress,
  stepIndexAtProgress,
} from '../src/state/nav.ts';
import { beginPackageLoad, finishPackageLoad, isCurrentPackageLoad, useApp } from '../src/state/store.ts';
import {
  adaptRustRoute,
  adaptSearchHits,
  buildStationFromPackage,
  kanaFallbackCategory,
  mapRustCategory,
} from '../src/wasm/stationAdapter.ts';
import type {
  PkgInfo,
  PkgPoi,
  QuickPickItem,
  RustCategoriesResponse,
  RustNearestResponse,
  RustRouteOutcome,
  RustSearchResponse,
  RustStationInfo,
} from '../src/wasm/types.ts';

const SCRIPT_DIR = path.dirname(fileURLToPath(import.meta.url));
const WEB_DIR = path.resolve(SCRIPT_DIR, '..');
const REPO_ROOT = path.resolve(WEB_DIR, '..', '..');
const WASM_DIR = path.join(WEB_DIR, 'public', 'wasm');
const SYNTHETIC_PATH = path.join(WASM_DIR, 'synthetic.knznav');
const KNZ_WEB_PATH = path.join(REPO_ROOT, 'crates', 'knz-ffi', 'web', 'knz-web.js');

if (!fs.existsSync(SYNTHETIC_PATH)) {
  throw new Error(`Missing ${SYNTHETIC_PATH} — run \`npm run build:wasm\` first.`);
}

let failures = 0;
const check = (name: string, fn: () => void | Promise<void>) =>
  Promise.resolve()
    .then(fn)
    .then(() => console.log(`  ✓ ${name}`))
    .catch((err) => {
      failures++;
      console.error(`  ✗ ${name}: ${err instanceof Error ? err.message : String(err)}`);
    });

async function loadNodeWasm(backend: 'webgpu' | 'webgl2') {
  const dir = path.join(WASM_DIR, `pkg-${backend}`);
  const jsUrl = pathToFileURL(path.join(dir, 'knz_ffi.js')).href;
  const wasmBytes = fs.readFileSync(path.join(dir, 'knz_ffi_bg.wasm'));
  const glue = await import(jsUrl);
  glue.initSync({ module: wasmBytes });
  return glue;
}

const { FrameReader, LABEL_FLOOR_TAG, LABEL_MARKER, LABEL_TIER_MASK, MARKER, SURFACE } = await import(pathToFileURL(KNZ_WEB_PATH).href);
const archive = fs.readFileSync(SYNTHETIC_PATH);

console.log(`\nRust Wasm Core + Web Verification (${(archive.byteLength / 1024).toFixed(0)} KiB synthetic.knznav)`);

const webgpuGlue = await loadNodeWasm('webgpu');
const webgl2Glue = await loadNodeWasm('webgl2');

await check('1. split wasm modules compile one backend each & ABI v5', () => {
  assert.equal(webgpuGlue.knzAbiVersion(), webgl2Glue.knzAbiVersion());
  assert.equal(
    webgpuGlue.knzAbiVersion(),
    5,
    `expected ABI 5, got ${webgpuGlue.knzAbiVersion()}`,
  );
  assert.deepEqual(webgpuGlue.KnzMap.compiledBackends(), ['webgpu']);
  assert.deepEqual(webgl2Glue.KnzMap.compiledBackends(), ['webgl2']);
});

const builder = new webgpuGlue.KnzPackageBuilder(archive.byteLength);
for (let offset = 0; offset < archive.byteLength; offset += 16384) {
  builder.append(archive.subarray(offset, offset + 16384));
}
assert.equal(builder.filled(), archive.byteLength);
const pkg = builder.finish('full');
builder.free();

const session = new webgpuGlue.KnzSession(pkg);
const callSession = <T,>(method: string, payload?: unknown): T =>
  JSON.parse(session.call(method, payload === undefined ? '' : JSON.stringify(payload))) as T;

const info = JSON.parse(pkg.infoJson()) as PkgInfo;
const rawPois = JSON.parse(pkg.poisJson()) as PkgPoi[];
const quickPicks = callSession<{ picks?: QuickPickItem[] }>('position.quick_picks').picks ?? [];
const categoriesRes = callSession<RustCategoriesResponse>('search.categories');
const levelIdsByIndex = info.levels.map((l) => l.level_id);
const baseStation = buildStationFromPackage(info, rawPois, quickPicks, {
  source: 'synthetic',
  sizeBytes: archive.byteLength,
  categories: categoriesRes,
});
// `import.meta.env` is undefined under `node --experimental-strip-types`, so pass `isDev` explicitly.
const releaseStation = hydrateStationLockers(baseStation, undefined, undefined, false);
const station = hydrateStationLockers(baseStation, undefined, undefined, true);
const poiById = new Map(station.pois.map((p) => [p.id, p]));

await check('2. station adapter hydrates floors, POIs, elevators, lockers, and Store Pages', () => {
  assert.equal(station.meta.id, 'synthetic-interchange');
  assert.equal(station.floors.length, 4, 'expected 4 deduplicated storeys (B1F, 1F, 2F, 3F)');
  assert.equal(station.levelAlias['level-1f-annex'], 'level-1f', 'annex must alias to canonical 1F');
  assert.ok(station.pois.length >= 20, `expected >= 20 POIs, got ${station.pois.length}`);
  assert.equal(station.elevators.length, 2, 'expected 2 elevator assets (ev-a, ev-b)');

  // Locker telemetry hydrated deterministically on synthetic fixture
  const lockerPoi = station.pois.find((p) => p.category === 'locker');
  assert.ok(lockerPoi?.locker, 'locker POI must have hydrated LockerInfo');
  assert.equal(lockerPoi.locker.reservable, true, 'synthetic locker bank should be reservable');
  assert.equal(lockerBankStatus(lockerPoi.locker), 'available');
  assert.ok(extractLockerPaymentMethods(lockerPoi.locker).length > 0);
  assert.deepEqual(synthesizeLockerInfo('poi-lockers'), lockerPoi.locker);
  assert.equal(releaseStation, baseStation, 'release builds must not hydrate demo locker availability');
  assert.ok(
    releaseStation.pois.filter((p) => p.category === 'locker').every((p) => !p.locker),
    'release locker POIs must carry no demo LockerInfo',
  );

  // Store pages match synthetic food/shop POIs
  const cafePoi = station.pois.find((p) => p.id === 'poi-cafe');
  assert.ok(cafePoi && cafePoi.category === 'food', 'poi-cafe should classify as food');
  const store = matchStoreProfile(cafePoi, SYNTHETIC_STORE_PROFILES);
  assert.ok(store, 'poi-cafe must match a synthetic StoreProfile');
  assert.ok(resolveHeroImageUrl(store.hero_image)?.startsWith('data:image/svg+xml'));
  assert.equal(formatStoreTag('Step-free', 'ja'), '段差なし');
  assert.equal(mapRustCategory('restroom', 'restroom.wheelchair', null, undefined, true).restroom?.accessible, true);
});

await check('3. every POI reachable from hereNodeId via Rust route.plan', () => {
  for (const poi of station.pois) {
    const out = callSession<RustRouteOutcome>('route.plan', {
      from: { node_id: station.hereNodeId },
      to: { poi_id: poi.id },
      profile: 'fastest',
      now_unix_ms: 0,
      guidance: false,
    });
    assert.equal(out.outcome, 'route', `POI ${poi.id} unreachable from node ${station.hereNodeId}`);
  }
});

const platform1 = station.pois.find((p) => p.id === 'poi-platform-1')!;
let stepFreeGuided = null as ReturnType<typeof adaptRustRoute>;

await check('4. safety contract: Step-free detours ev-b → ev-a and refuses stairs when both are out', () => {
  assert.ok(platform1, 'poi-platform-1 must exist');

  // Fastest uses stairs/escalators
  const fast = callSession<RustRouteOutcome>('route.plan', {
    from: { node_id: station.hereNodeId },
    to: { poi_id: platform1.id },
    profile: 'fastest',
    now_unix_ms: 0,
    guidance: true,
  });
  assert.equal(fast.outcome, 'route');
  const fastGuided = adaptRustRoute(fast, levelIdsByIndex, station.levelAlias)!;
  assert.ok(fastGuided.steps.some((s) => s.kind === 'stairs' || s.kind === 'escalator'), 'fastest should use stairs/escalator');

  // Step-free avoids stairs completely (uses ev-b)
  const sf1 = callSession<RustRouteOutcome>('route.plan', {
    from: { node_id: station.hereNodeId },
    to: { poi_id: platform1.id },
    profile: 'step_free',
    now_unix_ms: 0,
    guidance: true,
  });
  assert.equal(sf1.outcome, 'route');
  stepFreeGuided = adaptRustRoute(sf1, levelIdsByIndex, station.levelAlias)!;
  assert.equal(stepFreeGuided.summary.stepFree, true);
  assert.ok(!stepFreeGuided.steps.some((s) => s.kind === 'stairs' || s.kind === 'escalator'));
  const evStep = findNextElevatorOutageStep(stepFreeGuided, 1);
  assert.ok(evStep?.connectorId, 'step-free route must include an identifiable elevator step');

  // Block first elevator → detours via second elevator
  callSession('asset.block', { asset_id: evStep.connectorId });
  const sf2 = callSession<RustRouteOutcome>('route.plan', {
    from: { node_id: station.hereNodeId },
    to: { poi_id: platform1.id },
    profile: 'step_free',
    now_unix_ms: 0,
    guidance: true,
  });
  assert.equal(sf2.outcome, 'route');
  const sf2Guided = adaptRustRoute(sf2, levelIdsByIndex, station.levelAlias)!;
  const evStep2 = findNextElevatorOutageStep(sf2Guided, 1);
  assert.ok(evStep2?.connectorId && evStep2.connectorId !== evStep.connectorId, 'detour must use the alternate elevator');
  assert.ok(!sf2Guided.steps.some((s) => s.kind === 'stairs' || s.kind === 'escalator'));

  // Block second elevator → typed refusal, NEVER stairs
  callSession('asset.block', { asset_id: evStep2.connectorId });
  const sf3 = callSession<RustRouteOutcome>('route.plan', {
    from: { node_id: station.hereNodeId },
    to: { poi_id: platform1.id },
    profile: 'step_free',
    now_unix_ms: 0,
    guidance: true,
  });
  assert.equal(sf3.outcome, 'step_free_blocked_by_outage');
  assert.equal(sf3.non_step_free_alternative_available, true);
  assert.ok(sf3.staff_assistance_pois.length > 0, 'refusal must include staff assistance POIs');

  callSession('asset.clear_user_blocks');
});

await check('5. bilingual search via Rust search.query + kana fallback', () => {
  for (const [text, locale] of [
    ['といれ', 'ja'],
    ['トイレ', 'ja'],
    ['toilet', 'en'],
    ['locker', 'en'],
    ['かいさつ', 'ja'],
  ] as const) {
    const res = callSession<RustSearchResponse>('search.query', {
      text,
      locale,
      rank_by_walking: { from: { node_id: station.hereNodeId }, profile: 'fastest' },
      limit: 20,
    });
    let hits = adaptSearchHits(res.hits, poiById);
    if (hits.length === 0) {
      const cat = kanaFallbackCategory(text);
      assert.ok(cat, `expected direct hits or kana category fallback for "${text}"`);
      const res2 = callSession<RustSearchResponse>('search.query', {
        text: '',
        category: cat,
        locale,
        rank_by_walking: { from: { node_id: station.hereNodeId }, profile: 'fastest' },
        limit: 20,
      });
      hits = adaptSearchHits(res2.hits, poiById);
    }
    assert.ok(hits.length > 0, `no search hits for "${text}"`);
  }
  const empty = callSession<RustSearchResponse>('search.query', { text: 'zzqxj', locale: 'en', limit: 20 });
  assert.equal(empty.hits.length, 0);
});

await check('6. KnzMap.withSession headless frame, FrameReader labels, pick & position.scrub', () => {
  // Re-plan route so guidance is active on the session
  const planned = callSession<RustRouteOutcome>('route.plan', {
    from: { node_id: station.hereNodeId },
    to: { poi_id: platform1.id },
    profile: 'step_free',
    now_unix_ms: 0,
    guidance: true,
  });
  assert.equal(planned.outcome, 'route');

  const map = webgpuGlue.KnzMap.withSession(pkg, session);
  map.setViewport(780, 1688, 2, 64, 68, 180, 0);
  const reader = new FrameReader(webgpuGlue.knzMemory(), map);
  const shown = map.renderFrame(0);
  const frame = reader.frameOut();
  assert.equal(frame.surfaceStatus, SURFACE.SKIPPED);
  assert.ok(shown > 0, 'expected visible labels from FrameReader');

  const catalog = JSON.parse(map.call('map.labels_catalog', '')).labels;
  const labels: { id: number; x: number; y: number; flags: number }[] = [];
  reader.eachLabel(shown, (id: number, x: number, y: number, _tier: number, flags: number) =>
    labels.push({ id, x, y, flags }),
  );
  const poiLabel = labels.find((l) => !(l.flags & (LABEL_FLOOR_TAG | LABEL_MARKER)) && catalog[l.id]?.kind === 'poi');
  assert.ok(poiLabel, 'expected at least one visible POI label');
  const picked = JSON.parse(map.call('map.pick', JSON.stringify({ x_pt: poiLabel.x, y_pt: poiLabel.y, select: true })));
  assert.equal(picked.hit?.poi_id, catalog[poiLabel.id].poi_id);

  // Scrub along active guidance and verify FrameOut.position updates
  const scrubbed = callSession<{ estimate: { xyz: [number, number, number] }; route_progress?: { progress_m: number } }>(
    'position.scrub',
    { progress_m: 12, timestamp_ms: 1000 },
  );
  assert.ok(scrubbed.estimate, 'position.scrub should produce an estimate');
  assert.ok((scrubbed.route_progress?.progress_m ?? 0) >= 10);
  map.renderFrame(0.016);
  const after = reader.frameOut();
  assert.ok((after.position.flags & 1) !== 0, 'FrameOut.position should be present after scrub');
  map.free();
});

await check('7. nav helpers, comparators, and store endpoint/load guards', () => {
  assert.ok(stepFreeGuided, 'need stepFreeGuided from check 4');
  const total = stepFreeGuided.cumulative.at(-1)!;
  assert.ok(total > 10);
  const pMid = pointAt(stepFreeGuided, total * 0.5);
  assert.ok(Number.isFinite(pMid.x) && Number.isFinite(pMid.y));
  assert.ok(stepIndexAtProgress(stepFreeGuided, total) === stepFreeGuided.steps.length - 1);
  assert.equal(remainingAtProgress(stepFreeGuided, total).arrived, true);
  assert.ok(levelAtProgress(stepFreeGuided, 0, '2d', (id) => station.floors.find((f) => f.levelId === id)?.zM ?? 0));
  assert.equal(demoWalkSpeedMps(DEMO_SPEED_MULTIPLIERS[1]), 2.8);
  assert.ok(Math.abs(headingToCameraAzimuth(Math.PI / 2)) < 1e-9);

  assert.equal(compareCost(Infinity, Infinity), 0);
  assert.ok(compareCost(10, Infinity) < 0);
  assert.equal(sortPois(station.pois.slice(0, 5), 'near', () => Infinity, 'en').length, 5);
  // Nearest first never puts a broken lift ahead of a working one, however close.
  const [broken, working] = station.pois.slice(0, 2);
  const sorted = sortPois([broken, working], 'near', (p) => (p === broken ? 1 : 100), 'en', () => 0, (p) => p === broken);
  assert.deepEqual(sorted.map((p) => p.id), [working.id, broken.id]);

  useApp.getState().usePackage(station, null);
  useApp.getState().startMapPick('from');
  useApp.getState().resolveMapPoint({ levelId: 'level-1f', x: -10, y: 8, z: 0 });
  useApp.getState().startMapPick('to');
  useApp.getState().resolveMapPoint({ levelId: 'level-b1', x: 10, y: -17, z: -6 });
  assert.equal(useApp.getState().routeFrom, 'map');
  assert.equal(useApp.getState().routeTo, 'map');
  useApp.getState().swapEndpoints();
  assert.equal(useApp.getState().fromMapPin?.levelId, 'level-b1');
  assert.equal(useApp.getState().toMapPin?.levelId, 'level-1f');

  const t1 = beginPackageLoad();
  const t2 = beginPackageLoad();
  assert.equal(isCurrentPackageLoad(t1.gen), false);
  assert.equal(t1.signal.aborted, true);
  assert.equal(isCurrentPackageLoad(t2.gen), true);
  finishPackageLoad(t2.gen);
  useApp.getState().goHome();
});

await check('8. search.categories, map.set_result_set pins/quiet mode, and one-level back stack', () => {
  assert.equal(categoriesRes.has_zones, false, 'synthetic station has no fare zones');
  assert.ok(categoriesRes.chips.length === 9, `expected 9 quick chips, got ${categoriesRes.chips.length}`);
  assert.ok(station.quickChips.every((c) => c.count > 0), 'hydrated quickChips must omit count === 0');
  assert.ok(station.categories.every((c) => c.count > 0), 'hydrated categories must omit count === 0');
  assert.ok(station.quickChips.some((c) => c.id === 'restroom'), 'synthetic station should have restroom chip');

  // paid filter is a no-op when has_zones === false
  const restroomAll = callSession<RustSearchResponse>('search.query', { category: 'restroom', locale: 'en', limit: 50 });
  const restroomPaid = callSession<RustSearchResponse>('search.query', {
    category: 'restroom',
    paid: 'paid',
    locale: 'en',
    limit: 50,
  });
  assert.equal(restroomPaid.hits.length, restroomAll.hits.length);
  assert.ok(restroomAll.hits.length > 0);
  assert.ok(restroomAll.hits.every((h) => h.stanavi_icon === 'toilet'));

  // map.set_result_set emits MARKER.RESULT_PIN records, quiets regular labels, and clears cleanly
  const map = webgpuGlue.KnzMap.withSession(pkg, session);
  map.setViewport(780, 1688, 2, 64, 68, 180, 0);
  const reader = new FrameReader(webgpuGlue.knzMemory(), map);
  const targetIds = restroomAll.hits.map((h) => h.poi_id);
  const setRes = JSON.parse(map.call('map.set_result_set', JSON.stringify({ poi_ids: targetIds })));
  assert.equal(setRes.active, true);
  assert.equal(setRes.count, targetIds.length);
  const shown = map.renderFrame(0);
  const recs: { id: number; tier: number; flags: number }[] = [];
  reader.eachLabel(shown, (id: number, _x: number, _y: number, tier: number, flags: number) =>
    recs.push({ id, tier, flags }),
  );
  const resultPins = recs.filter((r) => (r.flags & LABEL_MARKER) !== 0 && (r.tier & LABEL_TIER_MASK) === MARKER.RESULT_PIN);
  const regularPoiLabels = recs.filter((r) => (r.flags & (LABEL_MARKER | LABEL_FLOOR_TAG)) === 0);
  assert.ok(resultPins.length > 0, 'expected visible result pins when result set is active');
  assert.equal(regularPoiLabels.length, 0, 'regular POI labels must go quiet while result set is active');

  const cleared = JSON.parse(map.call('map.set_result_set', JSON.stringify({ poi_ids: [] })));
  assert.equal(cleared.active, false);
  const afterShown = map.renderFrame(0);
  const afterRecs: { id: number; tier: number; flags: number }[] = [];
  reader.eachLabel(afterShown, (id: number, _x: number, _y: number, tier: number, flags: number) =>
    afterRecs.push({ id, tier, flags }),
  );
  assert.equal(
    afterRecs.filter((r) => (r.flags & LABEL_MARKER) !== 0 && (r.tier & LABEL_TIER_MASK) === MARKER.RESULT_PIN).length,
    0,
    'clearing result set must remove result pins',
  );
  assert.ok(
    afterRecs.filter((r) => (r.flags & (LABEL_MARKER | LABEL_FLOOR_TAG)) === 0).length > 0,
    'clearing result set must restore regular POI labels',
  );
  map.free();

  // One-level back stack in web store: category/submitted search -> detail -> category -> home
  useApp.getState().usePackage(station, null);
  useApp.getState().openCategory('restroom');
  assert.equal(useApp.getState().mode, 'category');
  useApp.getState().selectPoi(targetIds[0]);
  assert.equal(useApp.getState().mode, 'detail');
  assert.equal(useApp.getState().returnMode, 'category');
  useApp.getState().back();
  assert.equal(useApp.getState().mode, 'category', 'closing detail must return to category results');
  useApp.getState().back();
  assert.equal(useApp.getState().mode, 'home', 'closing category results must return to home');

  useApp.getState().openSearch();
  useApp.getState().submitSearch('toilet');
  assert.equal(useApp.getState().mode, 'category');
  assert.equal(useApp.getState().resultQuery, 'toilet');
  useApp.getState().selectPoi(targetIds[0]);
  assert.equal(useApp.getState().mode, 'detail');
  useApp.getState().back();
  assert.equal(useApp.getState().mode, 'category');
  assert.equal(useApp.getState().resultQuery, 'toilet');
  useApp.getState().goHome();
});

await check('9. walking-time rows match the route preview and search.nearest groups by zone', () => {
  const from = { node_id: station.hereNodeId };
  const res = callSession<RustSearchResponse>('search.query', {
    category: 'restroom',
    locale: 'en',
    limit: 20,
    rank_by_walking: { from, profile: 'fastest' },
  });
  const rows = res.hits.filter((h) => h.walk_s != null && h.zone_relation === 'same_zone');
  assert.ok(rows.length > 0, 'no same-zone restroom ranked by walking');
  for (const hit of rows) {
    const out = callSession<RustRouteOutcome>('route.plan', { from, to: { poi_id: hit.poi_id }, profile: 'fastest', now_unix_ms: 0, guidance: false });
    assert.equal(out.outcome, 'route');
    if (out.outcome !== 'route') continue;
    assert.ok(Math.abs(out.duration_s - (hit.walk_s ?? NaN)) <= 1, `${hit.poi_id}: row ${hit.walk_s} s vs preview ${out.duration_s} s`);
  }
  const near = callSession<RustNearestResponse>('search.nearest', {
    categories: ['restroom', 'locker'],
    locale: 'en',
    rank_by_walking: { from, profile: 'fastest' },
  });
  assert.equal(near.position_known, true);
  assert.equal(near.groups.length, 2);
  for (const group of near.groups) {
    assert.ok(group.hits.length <= Math.min(group.count, 5), `${group.id}: ${group.hits.length} rows of ${group.count}`);
    if (group.hero) assert.equal(group.hero.zone_relation, 'same_zone', `${group.id} hero must be on the traveller's side of the gates`);
  }
});

await check('10. zoom gesture keeps cameraSpanM synchronized so locate preserves zoom span', () => {
  const map = webgpuGlue.KnzMap.withSession(pkg, session);
  map.setViewport(780, 1688, 2, 64, 68, 180, 0);
  const initialView = JSON.parse(map.describe()).view as { span_m: number };
  assert.ok(Math.abs(map.cameraSpanM() - initialView.span_m) < 1e-3, 'cameraSpanM matches describe().view.span_m');

  // Zoom in aggressively via pinch/wheel gesture so span drops well below 80 m.
  map.gesture(195, 320, 0, 0, 4.0, 0, 0);
  const zoomedSpan = map.cameraSpanM();
  const zoomedView = JSON.parse(map.describe()).view as { span_m: number };
  assert.ok(zoomedSpan < initialView.span_m * 0.5, `expected zoom gesture to shrink span: ${zoomedSpan} vs ${initialView.span_m}`);
  assert.ok(Math.abs(zoomedSpan - zoomedView.span_m) < 1e-3, 'cameraSpanM stays synchronized after zoom gesture');

  // Locate centers on current node using `Math.min(curSpan, 80)` and preserves the zoomed-in span.
  const here = station.nodeCoords[station.hereNodeId];
  assert.ok(here, 'station must have hereNodeId coordinates');
  const located = JSON.parse(
    map.call('map.fly_to', JSON.stringify({ east: here.x, north: here.y, span_m: Math.min(zoomedSpan, 80) })),
  ) as { span_m: number };
  assert.ok(
    Math.abs(located.span_m - Math.min(zoomedSpan, 80)) < 1e-3,
    `locate must preserve zoomed span ${Math.min(zoomedSpan, 80)}, got ${located.span_m}`,
  );
  map.free();
});

await check('11. active navigation Rust nav.* lifecycle (start, scrub, pause/resume, step, set_options, end)', () => {
  const planned = callSession<RustRouteOutcome>('route.plan', {
    from: { node_id: station.hereNodeId },
    to: { poi_id: platform1.id },
    profile: 'fastest',
    now_unix_ms: 1_000,
    guidance: true,
  });
  assert.equal(planned.outcome, 'route');

  const started = callSession<{ nav: import('../src/wasm/types.ts').RustNavState }>('nav.start', {
    mode: 'live',
    locale: 'en',
    now_ms: 1_000,
  });
  assert.ok(started.nav, 'nav.start must return NavState');
  assert.equal(started.nav.phase.kind, 'guiding');
  assert.ok(started.nav.banner.primary.text.length > 0, 'banner.primary.text must be populated');
  assert.ok(started.nav.hud.strip.length >= 1, 'hud.strip must carry floor segments');

  // Scrub feeds Trip and returns fresh NavState alongside estimate
  const scrubbed = callSession<{ estimate: unknown; nav?: import('../src/wasm/types.ts').RustNavState }>(
    'position.scrub',
    { progress_m: 15.0, timestamp_ms: 2_000 },
  );
  assert.ok(scrubbed.estimate && scrubbed.nav, 'position.scrub must return estimate + nav');
  assert.ok(scrubbed.nav.progress_m >= 14.0);

  // Pause -> Resume
  const paused = callSession<{ nav: import('../src/wasm/types.ts').RustNavState }>('nav.pause', { now_ms: 2_500 });
  assert.equal(paused.nav.phase.kind, 'paused');
  const resumed = callSession<{ nav: import('../src/wasm/types.ts').RustNavState }>('nav.resume', { now_ms: 3_000 });
  assert.notEqual(resumed.nav.phase.kind, 'paused');

  // Step-through next & prev
  const nextStep = callSession<{ nav: import('../src/wasm/types.ts').RustNavState }>('nav.step_through.next', {
    now_ms: 3_500,
  });
  const prevStep = callSession<{ nav: import('../src/wasm/types.ts').RustNavState }>('nav.step_through.prev', {
    now_ms: 4_000,
  });
  assert.ok(prevStep.nav.step_index <= nextStep.nav.step_index);

  // Mid-trip profile switch via nav.set_options (including indoor -> fastest explicit prefer_indoor: false)
  const switched = callSession<{ nav: import('../src/wasm/types.ts').RustNavState; outcome?: string; guidance?: unknown }>(
    'nav.set_options',
    { profile: 'step_free', prefer_indoor: false, locale: 'ja', now_ms: 4_500 },
  );
  assert.equal(switched.outcome, 'route');
  assert.equal(switched.nav.locale, 'ja');
  assert.ok(switched.guidance, 'nav.set_options must return current-position guidance');

  const toIndoor = callSession<{ nav: import('../src/wasm/types.ts').RustNavState; outcome?: string; guidance?: unknown }>(
    'nav.set_options',
    { profile: 'fastest', prefer_indoor: true, now_ms: 4_700 },
  );
  assert.equal(toIndoor.outcome, 'route');
  assert.ok(toIndoor.guidance, 'switching to indoor must return guidance');

  const backToFastest = callSession<{ nav: import('../src/wasm/types.ts').RustNavState; outcome?: string; guidance?: unknown }>(
    'nav.set_options',
    { profile: 'fastest', prefer_indoor: false, now_ms: 4_850 },
  );
  assert.equal(backToFastest.outcome, 'route');
  assert.ok(backToFastest.guidance, 'switching indoor -> fastest with prefer_indoor: false must replan');

  // End + undo_end
  const ended = callSession<{ nav: import('../src/wasm/types.ts').RustNavState }>('nav.end', { now_ms: 5_000 });
  assert.equal(ended.nav.phase.kind, 'ended');
  const undone = callSession<{ nav: import('../src/wasm/types.ts').RustNavState }>('nav.undo_end', { now_ms: 6_000 });
  assert.notEqual(undone.nav.phase.kind, 'ended');
});

await check('12. five languages: BCP-47 tags, Rust-resolved names and the Japanese signage second line', () => {
  for (const [tag, lang] of [['ja-JP', 'ja'], ['en-GB', 'en'], ['zh-TW', 'zh-Hant'], ['zh-HK', 'zh-Hant'], ['zh-CN', 'zh-Hans'], ['zh', 'zh-Hans'], ['ko-KR', 'ko'], ['fr', 'en'], ['', 'ja']] as const) {
    assert.equal(parseLang(tag), lang, tag);
  }
  assert.equal(uiLocale('ko'), 'en');
  const gate = { ja: '中央改札', en: 'Central Gate', 'zh-Hant': '中央改札', 'zh-Hans': '中央改札', ko: 'Central Gate' };
  assert.equal(pickL10n(gate, 'zh-Hant'), '中央改札');
  assert.equal(secondaryJa(gate, 'ko'), '中央改札');
  assert.equal(secondaryJa(gate, 'zh-Hans'), undefined, 'already the sign');
  assert.equal(secondaryJa({ ...gate, _generic: true }, 'en'), undefined, 'a label is not a sign');
  assert.equal(pickL10n({ ja: '戻る', en: 'Back' }, 'ko'), 'Back', 'UI copy falls back to English');

  // The Rust core resolves every name for every language; the adapter keeps them.
  const poi = station.pois.find((p) => p.name['zh-Hant'] !== undefined);
  assert.ok(poi, 'POI names carry the five languages from Rust');
  const hits = callSession<RustSearchResponse>('search.query', { text: poi.name.ja, lang: 'zh-TW', limit: 5 });
  const hit = hits.hits.find((h) => h.poi_id === poi.id);
  assert.ok(hit?.display, 'a lang call carries display names');
  assert.equal(hit.display.lang, 'zh-Hant');
  assert.equal(hit.display.name, poi.name['zh-Hant']);
  assert.equal(hit.display.secondary_ja ?? undefined, secondaryJa(poi.name, 'zh-Hant'), 'Rust and the web agree on the second line');
  const info = callSession<RustStationInfo>('station.info', { lang: 'ko' });
  assert.equal(info.lang, 'ko');
  assert.equal(info.levels.length > 0, true);
});

await check('13. floor rail: compact window, steppers, gaps, stack bracket and spread clamp', () => {
  // Seven storeys or fewer: every floor, no window.
  assert.deepEqual(railWindow(7, 3), { start: 0, end: 7, compact: false });
  // A 12-storey tower (top-down: 30F 29F 28F 7F 6F 5F 4F 3F 2F 1F B1 B2): five pills around the active floor.
  const ords = [30, 29, 28, 7, 6, 5, 4, 3, 2, 1, -1, -2];
  const floors = ords.map((o) => ({ levelId: `L${o}`, ordinal: o }));
  assert.deepEqual(railWindow(12, 0), { start: 0, end: 5, compact: true });
  assert.deepEqual(railWindow(12, 11), { start: 7, end: 12, compact: true });
  const mid = railWindow(12, 4);
  assert.deepEqual(mid, { start: 2, end: 7, compact: true });
  const [lo, hi] = offsetRange(12, 4);
  assert.deepEqual(railWindow(12, 4, lo), { start: 0, end: 5, compact: true });
  assert.deepEqual(railWindow(12, 4, hi), { start: 7, end: 12, compact: true });
  // 28F ⋯ 7F skips storeys: one divider, in a compact window only.
  const entries = railEntries(floors, mid);
  assert.deepEqual(entries.filter((e) => e.kind === 'gap'), [{ kind: 'gap', above: 2, below: 3 }]);
  assert.equal(entries.filter((e) => e.kind === 'floor').length, 5);
  assert.equal(railEntries(floors.slice(0, 7), railWindow(7, 0)).filter((e) => e.kind === 'gap').length, 0);
  // Steppers carry the route and result counts past either end.
  const past = offWindow(floors, mid, new Set(['L30', 'L-2']), new Map([['L29', 2], ['L1', 3], ['L-1', 1]]));
  assert.deepEqual(past.above, { route: true, count: 2, floors: 2 });
  assert.deepEqual(past.below, { route: true, count: 4, floors: 5 });
  // "All floors" stacks the active storey and at most four below.
  assert.deepEqual([...stackedLevels(floors, 'L5')].sort(), ['L1', 'L2', 'L3', 'L4', 'L5']);
  assert.equal(stackStoreys(floors, 'L5'), 5);
  assert.equal(stackStoreys(floors, 'L-2'), 1);
  // Dynamic spread ceiling: 2.2× for one storey down to 1.15× for five; single floor never spreads.
  assert.ok(Math.abs(explodeMax(1) - 2.2) < 1e-9 && Math.abs(explodeMax(5) - 1.15) < 1e-9 && Math.abs(explodeMax(9) - 1.15) < 1e-9);
  assert.equal(effectiveExplode(2.0, 'single_floor', 2), 1);
  assert.equal(effectiveExplode(2.0, 'stack', 5), 1.15);
  assert.equal(effectiveExplode(1.4, 'stack', 2), 1.4);
  assert.deepEqual(floorGroups(floors).map((g) => [g.key, g.floors.length]), [['above', 10], ['below', 2]]);
});

await check('14. map.set_cutaway_mode: single floor by default, stack keeps the requested spread', () => {
  const map = webgpuGlue.KnzMap.withSession(pkg, session);
  map.setViewport(780, 1688, 2, 64, 68, 180, 0);
  const call = (method: string, payload: unknown) => JSON.parse(map.call(method, JSON.stringify(payload)));
  call('map.set_mode', { mode: 'oblique_3d' });
  const view = () => JSON.parse(map.describe()).view as { cutaway_mode: string; explode: number; explode_requested: number; explode_max: number };
  assert.equal(view().cutaway_mode, 'single_floor');
  call('map.set_explode', { factor: 2.0 });
  call('map.set_cutaway_mode', { mode: 'stack' });
  const v = view();
  assert.equal(v.cutaway_mode, 'stack');
  assert.ok(Math.abs(v.explode_requested - 2.0) < 1e-6, `requested ${v.explode_requested}`);
  assert.ok(v.explode_max >= 1.15 - 1e-6 && v.explode_max <= 2.2 + 1e-6, `explode_max ${v.explode_max}`);
  call('map.set_cutaway_mode', { mode: 'single_floor' });
  assert.equal(view().cutaway_mode, 'single_floor');
  map.free();
});

/** A STORE-only zip, enough for a synthetic sidecar. */
function storeZip(files: [string, Uint8Array][]): Uint8Array {
  const crcTable = Array.from({ length: 256 }, (_, n) => {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    return c >>> 0;
  });
  const crc32 = (b: Uint8Array) => {
    let c = 0xffffffff;
    for (const x of b) c = crcTable[(c ^ x) & 0xff] ^ (c >>> 8);
    return (c ^ 0xffffffff) >>> 0;
  };
  const parts: number[] = [];
  const central: number[] = [];
  const u16 = (a: number[], v: number) => a.push(v & 0xff, (v >>> 8) & 0xff);
  const u32 = (a: number[], v: number) => a.push(v & 0xff, (v >>> 8) & 0xff, (v >>> 16) & 0xff, (v >>> 24) & 0xff);
  for (const [name, data] of files) {
    const nameBytes = new TextEncoder().encode(name);
    const offset = parts.length;
    const crc = crc32(data);
    u32(parts, 0x04034b50); u16(parts, 20); u16(parts, 0); u16(parts, 0); u32(parts, 0);
    u32(parts, crc); u32(parts, data.length); u32(parts, data.length); u16(parts, nameBytes.length); u16(parts, 0);
    parts.push(...nameBytes, ...data);
    u32(central, 0x02014b50); u16(central, 20); u16(central, 20); u16(central, 0); u16(central, 0); u32(central, 0);
    u32(central, crc); u32(central, data.length); u32(central, data.length); u16(central, nameBytes.length);
    u16(central, 0); u16(central, 0); u16(central, 0); u16(central, 0); u32(central, 0); u32(central, offset);
    central.push(...nameBytes);
  }
  const eocd: number[] = [];
  u32(eocd, 0x06054b50); u16(eocd, 0); u16(eocd, 0); u16(eocd, files.length); u16(eocd, files.length);
  u32(eocd, central.length); u32(eocd, parts.length); u16(eocd, 0);
  return new Uint8Array([...parts, ...central, ...eocd]);
}

await check('15. place-content sidecar joins by exact poi_id through KnzSession', () => {
  const cafe = station.pois.find((p) => p.id === 'poi-cafe');
  assert.ok(cafe, 'synthetic fixture has poi-cafe');
  const twinName = station.pois.find((p) => p.id !== cafe.id && p.name.en === cafe.name.en);
  const jpeg = new Uint8Array([0xff, 0xd8, 0xff, 0xe0, 1, 2, 3]);
  const stores = {
    stores: [
      { poi_id: 'poi-cafe', summary: { ja: 'コーヒー', en: 'Coffee' }, hours: '07:00-21:00', badges: ['wifi', 'Power'], hero_image: 'images/cafe.jpg' },
      { poi_id: 'poi-not-in-package', summary: 'never shown', badges: ['wifi'] },
      { poi_id: 'poi-books', hero_image: '../secret.jpg', badges: ['tax_free'] },
    ],
  };
  const zip = storeZip([
    ['stores.json', new TextEncoder().encode(JSON.stringify(stores))],
    ['images/cafe.jpg', jpeg],
  ]);
  assert.throws(() => session.loadSidecar(new Uint8Array([1, 2, 3])), /not_a_zip/);
  session.loadSidecar(zip);
  const summary = callSession<ContentSummary>('content.summary', { lang: 'en' });
  assert.equal(summary.loaded, true);
  assert.equal(summary.unmatched, 1);
  assert.equal(summary.rejected_images, 1);
  const byId = new Map(summary.records.map((r) => [r.poi_id, r]));
  assert.equal(byId.get('poi-cafe')?.summary, 'Coffee');
  assert.deepEqual(byId.get('poi-cafe')?.badges, ['wifi', 'power']);
  assert.equal(byId.get('poi-books')?.hero_image, undefined);
  if (twinName) assert.equal(byId.has(twinName.id), false, 'a same-named POI inherits nothing');
  assert.equal(callSession<ContentSummary>('content.summary', { lang: 'ja' }).records[0].summary, 'コーヒー');
  assert.deepEqual(callSession<ContentSummary>('content.summary', { lang: 'en', badge: 'tax_free' }).records.map((r) => r.poi_id), ['poi-books']);
  assert.deepEqual(Array.from(session.contentImage('poi-cafe')), Array.from(jpeg));
  assert.equal(session.contentImage('poi-books').byteLength, 0);
  // The station still routes with a sidecar attached.
  assert.equal(callSession<RustRouteOutcome>('route.plan', { from: { node_id: station.hereNodeId }, to: { poi_id: 'poi-cafe' }, profile: 'fastest', now_unix_ms: 0, guidance: false }).outcome, 'route');
  callSession('content.clear_sidecar');
  assert.equal(callSession<ContentSummary>('content.summary', {}).loaded, false);
});

await check('16. ABI v5 map.set_pip & FrameReader pipFlags/pipTransitionIndex', () => {
  const stepFree = callSession<{ outcome: string }>('route.plan', {
    from: { poi_id: 'poi-entrance-sw' },
    to: { poi_id: 'poi-platform-3' },
    profile: 'step_free',
    now_unix_ms: 1800000000000,
  });
  assert.equal(stepFree.outcome, 'route');
  const map = webgpuGlue.KnzMap.withSession(pkg, session);
  const reader = new FrameReader(webgpuGlue.knzMemory(), map);
  map.setViewport(780, 1688, 2, 64, 68, 180, 0);
  const enabled = JSON.parse(
    map.call('map.set_pip', JSON.stringify({
      enabled: true,
      rect_pt: [12, 420, 160, 532],
      corner_radius_pt: 14,
      expanded: false,
      transition_index: 0,
    })),
  ) as { active: boolean; kind?: string; stops?: unknown[]; transition_index?: number };
  assert.equal(enabled.active, true);
  assert.equal(enabled.kind, 'elevator');
  assert.equal(enabled.transition_index, 0);
  assert.ok(Array.isArray(enabled.stops) && enabled.stops.length >= 2);
  map.renderFrame(1 / 60);
  const f1 = reader.frameOut();
  assert.equal((f1.pipFlags & 0x01) !== 0, true, 'KNZ_PIP_ACTIVE should be set');
  assert.equal((f1.pipFlags & 0x04) !== 0, true, 'KNZ_PIP_ELEVATOR should be set');
  assert.equal(f1.pipTransitionIndex, 0);
  const disabled = JSON.parse(map.call('map.set_pip', JSON.stringify({ enabled: false }))) as { active: boolean };
  assert.equal(disabled.active, false);
  map.renderFrame(1 / 60);
  const f2 = reader.frameOut();
  assert.equal(f2.pipFlags, 0);
  assert.equal(f2.pipTransitionIndex, 0xffffffff);
  map.free();
});

session.free();
pkg.free();

if (failures > 0) {
  console.error(`\n${failures} check(s) failed`);
  process.exit(1);
}
console.log('\nAll Rust wasm routing/session checks passed.');
