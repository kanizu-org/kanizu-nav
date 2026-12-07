/**
 * Arena 0 Arrival Experience checks (PR-G7). Run: `npm run test:arrival`
 *
 *  1. finishArrivalNav preserves destination floor, 2D/3D viewMode, and camera bearing with 800 ms ease
 *  2. finishArrivalNav({ openDetails: true }) transitions cleanly to POI detail without resetting viewMode
 *  3. endNav delegates to finishArrivalNav when arrived, and keeps preview teardown mid-trip
 *  4. Arrival destination My Spot quick-save (POI + dropped map pin) and conditional sidecar profile join
 */
import assert from 'node:assert/strict';
import { recordToStoreProfile, storeSections } from '../src/data/placeContent.ts';
import { matchStoreProfile } from '../src/data/storePages.ts';
import type { Poi, Station } from '../src/domain/types.ts';
import { navState, setRustNavState } from '../src/state/nav.ts';
import { ARRIVAL_EXIT_DURATION_MS, ARRIVAL_EXIT_SPAN_M, useApp } from '../src/state/store.ts';
import { knzRuntime } from '../src/wasm/runtime.ts';
import { emptyStation } from '../src/wasm/stationAdapter.ts';
import type { RustNavState } from '../src/wasm/types.ts';

function makePoi(id: string, levelId: string, x: number, y: number, nodeId: number): Poi {
  return {
    id,
    category: 'food',
    kind: { ja: 'カフェ', en: 'Cafe' },
    name: { ja: 'カフェ・ソラ', en: 'Cafe Sora' },
    levelId,
    x,
    y,
    z: levelId === 'level-2f' ? 5 : 0,
    nodeId,
    zone: 'unpaid',
    priority: 1,
  };
}

function makeStation(): Station {
  const cafe = makePoi('poi-cafe', 'level-2f', 24.5, 11.2, 202);
  return {
    ...emptyStation(),
    meta: {
      id: 'demo-station',
      name: { ja: 'デモ駅', en: 'Demo Station' },
      source: 'knznav',
      credits: [],
    },
    floors: [
      { levelId: 'level-1f', shortName: '1F', name: { ja: '1階', en: '1F' }, zM: 0, ordinal: 0 },
      { levelId: 'level-2f', shortName: '2F', name: { ja: '2階', en: '2F' }, zM: 5, ordinal: 1 },
    ],
    levelAlias: {},
    defaultLevelId: 'level-1f',
    hereNodeId: 101,
    pois: [cafe],
  };
}

function makeArrivedNav(levelId: string, shortName: string): RustNavState {
  return {
    seq: 10,
    fence: { package_generation: 1, overlay_revision: 0 },
    mode: 'live',
    phase: { kind: 'arrived' },
    confidence: 'high',
    banner: {
      glyph: 'arrive',
      approximate: false,
      primary: { text: 'You have arrived', lang: 'en' },
      tone: 'success',
      anchors: [null, null],
    },
    hud: {
      remaining_m: 0,
      remaining_s: 0,
      progress: 1,
      floor_changes_left: 0,
      strip: [{ level_id: levelId, short_name: shortName, share: 1 }],
      strip_at: 1,
    },
    arrival: {
      arrived: true,
      level: { level_id: levelId, short_name: shortName },
      distance_m: 85,
      floor_changes: 1,
    },
    cues: [],
    step_index: 3,
    step_count: 4,
    progress_m: 85,
    locale: 'en',
    voice: 'alerts',
  };
}

let failures = 0;
const check = (name: string, fn: () => void | Promise<void>) =>
  Promise.resolve()
    .then(fn)
    .then(() => console.log(`  ✓ ${name}`))
    .catch((err) => {
      failures++;
      console.error(`  ✗ ${name}\n`, err);
    });

// Stub runtime methods to record exact camera/session calls without needing WebGL/WASM.
const calls: Array<{ name: string; arg?: unknown }> = [];
const origHasSession = knzRuntime.hasSession.bind(knzRuntime);
const origNavEnd = knzRuntime.navEnd.bind(knzRuntime);
const origClearRoute = knzRuntime.clearRoute.bind(knzRuntime);
const origClearSelection = knzRuntime.clearSelection.bind(knzRuntime);
const origSetFloor = knzRuntime.setFloor.bind(knzRuntime);
const origFlyTo = knzRuntime.flyTo.bind(knzRuntime);
const origSetMode = knzRuntime.setMode.bind(knzRuntime);

knzRuntime.hasSession = () => true;
knzRuntime.navEnd = (nowMs: number) => {
  calls.push({ name: 'nav.end', arg: nowMs });
  return null;
};
knzRuntime.clearRoute = () => {
  calls.push({ name: 'route.clear' });
};
knzRuntime.clearSelection = () => {
  calls.push({ name: 'map.clear_selection' });
};
knzRuntime.setFloor = (levelId: string) => {
  calls.push({ name: 'map.set_floor', arg: levelId });
};
knzRuntime.flyTo = (opts) => {
  calls.push({ name: 'map.fly_to', arg: opts });
};
knzRuntime.setMode = (mode) => {
  calls.push({ name: 'map.set_mode', arg: mode });
};

try {
  await check('1. finishArrivalNav preserves destination floor, 3D/2D viewMode, and bearing with 800 ms ease', () => {
    const station = makeStation();
    useApp.setState({
      station,
      activeLevel: 'level-2f',
      viewMode: '3d',
      preRouteViewMode: '2d',
      routeViewModeOverridden: false,
      mode: 'nav',
      routeFrom: 'here',
      routeTo: 'poi-cafe',
      selectedPoiId: 'poi-cafe',
      follow: true,
      headingUp: true,
      hereNodeId: 101,
      baseHereNodeId: 101,
    });
    navState.placed = true;
    navState.x = 24.5;
    navState.y = 11.2;
    setRustNavState(makeArrivedNav('level-2f', '2F'));
    calls.length = 0;

    useApp.getState().finishArrivalNav();

    const s = useApp.getState();
    assert.equal(s.mode, 'home');
    assert.equal(s.detent, 'peek');
    assert.equal(s.activeLevel, 'level-2f', 'must preserve destination floor');
    assert.equal(s.viewMode, '3d', 'must preserve 3D viewMode instead of snapping to preRouteViewMode 2d');
    assert.equal(s.preRouteViewMode, null);
    assert.equal(s.follow, false);
    assert.equal(s.hereNodeId, 202, 'traveller stays at arrived destination node');
    assert.equal(s.selectedPoiId, null);

    assert.ok(calls.some((c) => c.name === 'nav.end'), 'must call nav.end');
    assert.ok(calls.some((c) => c.name === 'route.clear'), 'must clear route');
    assert.ok(!calls.some((c) => c.name === 'map.set_mode'), 'must NOT force map.set_mode');
    assert.deepEqual(
      calls.find((c) => c.name === 'map.set_floor'),
      { name: 'map.set_floor', arg: 'level-2f' },
    );
    const fly = calls.find((c) => c.name === 'map.fly_to')?.arg as Record<string, unknown> | undefined;
    assert.ok(fly, 'must issue smooth map.fly_to on arrival exit');
    assert.equal(fly.east, 24.5);
    assert.equal(fly.north, 11.2);
    assert.equal(fly.span_m, ARRIVAL_EXIT_SPAN_M);
    assert.equal(fly.duration_ms, ARRIVAL_EXIT_DURATION_MS);
    assert.equal(fly.azimuth_rad, undefined, 'must preserve compass heading/bearing');
    assert.equal(fly.tilt_rad, undefined, 'must preserve tilt');
    assert.equal(fly.follow, undefined, 'must release follow');
  });

  await check('2. finishArrivalNav({ openDetails: true }) jumps to destination POI detail preserving floor & mode', () => {
    const station = makeStation();
    useApp.setState({
      station,
      activeLevel: 'level-2f',
      viewMode: '2d',
      preRouteViewMode: '3d',
      routeViewModeOverridden: true,
      mode: 'nav',
      routeTo: 'poi-cafe',
      selectedPoiId: 'poi-cafe',
    });
    setRustNavState(makeArrivedNav('level-2f', '2F'));
    calls.length = 0;

    useApp.getState().finishArrivalNav({ openDetails: true });

    const s = useApp.getState();
    assert.equal(s.mode, 'detail');
    assert.equal(s.selectedPoiId, 'poi-cafe');
    assert.equal(s.activeLevel, 'level-2f');
    assert.equal(s.viewMode, '2d');
    assert.ok(!calls.some((c) => c.name === 'map.set_mode'));
  });

  await check('3. endNav delegates to finishArrivalNav when arrived, and keeps preview teardown mid-trip', () => {
    const station = makeStation();
    // Arrived: endNav exits smoothly to browse preserving mode/floor.
    useApp.setState({
      station,
      activeLevel: 'level-2f',
      viewMode: '3d',
      preRouteViewMode: '2d',
      mode: 'nav',
      routeTo: 'poi-cafe',
    });
    setRustNavState(makeArrivedNav('level-2f', '2F'));
    calls.length = 0;

    useApp.getState().endNav();
    assert.equal(useApp.getState().mode, 'home');
    assert.equal(useApp.getState().viewMode, '3d');
    assert.ok(calls.some((c) => c.name === 'map.fly_to'));

    // Mid-trip (not arrived): endNav returns to route preview cleanly.
    useApp.setState({
      station,
      activeLevel: 'level-1f',
      viewMode: '3d',
      preRouteViewMode: '2d',
      mode: 'nav',
      routeTo: 'poi-cafe',
    });
    setRustNavState({
      ...makeArrivedNav('level-2f', '2F'),
      phase: { kind: 'guiding', maneuver: 1, stage: 'cruise' },
      arrival: undefined,
    });
    calls.length = 0;

    useApp.getState().endNav();
    assert.equal(useApp.getState().mode, 'route');
    assert.ok(!calls.some((c) => c.name === 'map.fly_to'));
  });

  await check('4. Arrival Card My Spot quick-save and strictly conditional sidecar join', () => {
    const station = makeStation();
    const cafe = station.pois[0];
    useApp.setState({ station, storeProfiles: [], mySpots: [] });

    // Without sidecar, no profile joins and all sections are false.
    assert.equal(matchStoreProfile(cafe, useApp.getState().storeProfiles), undefined);
    assert.equal(storeSections(undefined).hero, false);
    assert.equal(storeSections(undefined).hours, false);
    assert.equal(storeSections(undefined).badges, false);

    // With sidecar loaded for poi-cafe, hours + badges light up conditionally.
    const profile = recordToStoreProfile({
      poi_id: 'poi-cafe',
      hours: '07:00-21:00',
      badges: ['wifi', 'tax_free', 'power', 'seating'],
    });
    useApp.setState({ storeProfiles: [profile] });
    const matched = matchStoreProfile(cafe, useApp.getState().storeProfiles);
    assert.ok(matched);
    assert.equal(storeSections(matched).hero, false, 'no hero box without hero_image');
    assert.equal(storeSections(matched).hours, true);
    assert.equal(storeSections(matched).badges, true);

    // Quick-save & unsave arrived POI.
    const saved = useApp.getState().toggleSavePoi(cafe.id);
    assert.equal(saved.status, 'saved');
    assert.ok(useApp.getState().mySpots.some((s) => s.poiId === cafe.id));
    const removed = useApp.getState().toggleSavePoi(cafe.id);
    assert.equal(removed.status, 'removed');
    assert.ok(!useApp.getState().mySpots.some((s) => s.poiId === cafe.id));

    // Quick-save & unsave arrived dropped map pin.
    const pinRes = useApp.getState().toggleSavePoint({ levelId: 'level-2f', x: 10, y: 12, z: 5, name: '2F Spot' });
    assert.equal(pinRes.status, 'saved');
    assert.ok(useApp.getState().mySpots.some((s) => s.poiId === null && s.levelId === 'level-2f'));
  });
} finally {
  knzRuntime.hasSession = origHasSession;
  knzRuntime.navEnd = origNavEnd;
  knzRuntime.clearRoute = origClearRoute;
  knzRuntime.clearSelection = origClearSelection;
  knzRuntime.setFloor = origSetFloor;
  knzRuntime.flyTo = origFlyTo;
  knzRuntime.setMode = origSetMode;
  setRustNavState(null);
}

if (failures > 0) {
  console.error(`\n${failures} arrival experience check(s) failed.`);
  process.exit(1);
}
console.log('OK: Web arrival experience checks passed.');
