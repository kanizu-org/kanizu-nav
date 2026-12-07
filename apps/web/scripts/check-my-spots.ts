import assert from 'node:assert/strict';
import type { Poi, Station } from '../src/domain/types.ts';
import {
  buildMapMarkers,
  InMemorySpotStorage,
  MARKER_SAVED_SPOT_BASE,
  MAX_SPOT_NAME_LEN,
  MAX_SPOTS_PER_STATION,
  MY_SPOTS_LIMIT_MESSAGE,
  MY_SPOTS_STORAGE_KEY,
  MySpotStore,
  resolvedSpotToLocation,
  resolveMySpot,
  resolveSpotsForStation,
  sanitizeSpotName,
} from '../src/state/mySpots.ts';

function makePoi(overrides: Partial<Poi> & { id: string }): Poi {
  return {
    category: 'restroom',
    kind: { ja: 'トイレ', en: 'Restroom' },
    name: { ja: '北トイレ', en: 'North Restroom' },
    levelId: 'L1',
    x: 12.5,
    y: -8.25,
    z: 0,
    nodeId: 101,
    zone: 'unpaid',
    priority: 10,
    ...overrides,
  };
}

function makeStation(id: string, pois: Poi[], floors?: Station['floors']): Station {
  const effectiveFloors = floors ?? [
    { levelId: 'B1', ordinal: -1, shortName: 'B1F', name: { ja: 'B1F', en: 'B1F' }, zM: -5.0 },
    { levelId: 'L1', ordinal: 0, shortName: '1F', name: { ja: '1F', en: '1F' }, zM: 0.0 },
    { levelId: 'L2', ordinal: 1, shortName: '2F', name: { ja: '2F', en: '2F' }, zM: 5.5 },
  ];
  return {
    meta: {
      id,
      name: { ja: '青葉テスト駅', en: 'Aoba Test Station' },
      source: 'synthetic',
      credits: [],
    },
    floors: effectiveFloors,
    pois,
    lines: [],
    elevators: [],
    counts: { nodes: 10, edges: 12, pois: pois.length },
    hasZones: true,
    quickChips: [],
    categories: [],
    levelAlias: {},
    nodeCoords: {},
    hereNodeId: 1,
    defaultLevelId: effectiveFloors[0]?.levelId ?? 'L1',
  };
}

// 1. Per-station 10-spot quota: 11th rejected without dropping existing spots; separate station gets its own 10-spot quota.
{
  const storage = new InMemorySpotStorage();
  let seq = 0;
  let clock = 1_700_000_000_000;
  const store = new MySpotStore(storage, {
    now: () => ++clock,
    idGenerator: () => `spot-${++seq}`,
  });

  for (let i = 1; i <= MAX_SPOTS_PER_STATION; i++) {
    const res = store.saveOrUpdate({
      stationId: 'station-alpha',
      poiId: `poi-${i}`,
      levelId: 'L1',
      eastM: i * 2.0,
      northM: i * -1.5,
      upM: 0.0,
      name: `Place ${i}`,
    });
    assert.equal(res.status, 'saved', `spot #${i} should save`);
  }
  assert.equal(store.list('station-alpha').length, MAX_SPOTS_PER_STATION);

  // 11th spot on the same station is rejected cleanly; existing 10 spots stay intact.
  const eleventh = store.saveOrUpdate({
    stationId: 'station-alpha',
    poiId: 'poi-11',
    levelId: 'L1',
    eastM: 22.0,
    northM: -16.5,
    upM: 0.0,
    name: 'Place 11',
  });
  assert.deepEqual(eleventh, { status: 'limit_reached', limit: 10 });
  assert.equal(store.list('station-alpha').length, 10);
  assert.equal(store.findByPoi('station-alpha', 'poi-11'), undefined);
  assert.ok(store.findByPoi('station-alpha', 'poi-1'), 'oldest spot must not be dropped');

  // Saving an already-saved poiId updates rather than duplicating or failing the limit check.
  const updated = store.saveOrUpdate({
    stationId: 'station-alpha',
    poiId: 'poi-1',
    levelId: 'L2',
    eastM: 5.0,
    northM: 6.0,
    upM: 5.5,
    name: 'Place 1 Updated',
  });
  assert.equal(updated.status, 'updated');
  assert.equal(store.list('station-alpha').length, 10);
  assert.equal(store.findByPoi('station-alpha', 'poi-1')?.name, 'Place 1 Updated');

  // A different station has its own independent 10-spot quota.
  for (let i = 1; i <= MAX_SPOTS_PER_STATION; i++) {
    const res = store.saveOrUpdate({
      stationId: 'station-beta',
      poiId: null,
      levelId: 'B1',
      eastM: i * 1.0,
      northM: i * 1.0,
      upM: -5.0,
      name: `Beta Pin ${i}`,
    });
    assert.equal(res.status, 'saved', `beta spot #${i} should save`);
  }
  assert.equal(store.list('station-beta').length, 10);
  assert.equal(
    store.saveOrUpdate({
      stationId: 'station-beta',
      poiId: null,
      levelId: 'B1',
      eastM: 99,
      northM: 99,
      upM: -5.0,
      name: 'Beta Pin 11',
    }).status,
    'limit_reached',
  );

  // Storage payload remains compact (< 10 KB).
  const raw = storage.getItem(MY_SPOTS_STORAGE_KEY) ?? '';
  assert.ok(Buffer.byteLength(raw, 'utf8') < 10 * 1024, 'serialized spots must stay under 10 KB');
}

// 2. 40-character name cap (including multi-byte / emoji), rename, remove, and persistence across store re-creation.
{
  const storage = new InMemorySpotStorage();
  const longName = '  ' + 'あ'.repeat(55) + '  ';
  assert.equal(Array.from(sanitizeSpotName(longName)).length, MAX_SPOT_NAME_LEN);

  const emojiName = '⭐'.repeat(45);
  assert.equal(Array.from(sanitizeSpotName(emojiName)).length, MAX_SPOT_NAME_LEN);

  const store1 = new MySpotStore(storage, { now: () => 1000, idGenerator: () => 'spot-persist' });
  const saved = store1.saveOrUpdate({
    stationId: 'station-alpha',
    poiId: 'poi-locker',
    levelId: 'L1',
    eastM: 3.5,
    northM: 7.25,
    upM: 0.0,
    name: longName,
  });
  assert.equal(saved.status, 'saved');
  if (saved.status === 'saved') {
    assert.equal(Array.from(saved.spot.name).length, 40);
  }

  const renamed = store1.rename('spot-persist', '  ' + 'Meeting Point '.repeat(5));
  assert.ok(renamed);
  assert.equal(Array.from(renamed.name).length, 40);
  assert.ok(renamed.name.startsWith('Meeting Point'));

  // Reload from storage into a brand-new MySpotStore instance.
  const store2 = new MySpotStore(storage);
  const reloaded = store2.findById('spot-persist');
  assert.ok(reloaded);
  assert.equal(reloaded.name, renamed.name);
  assert.equal(reloaded.poiId, 'poi-locker');

  // Remove and verify persistence across reload.
  const removed = store2.remove('spot-persist');
  assert.ok(removed);
  const store3 = new MySpotStore(storage);
  assert.equal(store3.list('station-alpha').length, 0);
}

// 3. Package swap / changed poiId fallback: stale poiId survives package reload and resolves cleanly as a routable coordinate point (origin & destination).
{
  const storage = new InMemorySpotStorage();
  const store = new MySpotStore(storage, { now: () => 2000, idGenerator: () => 'spot-stale' });

  const oldPoi = makePoi({
    id: 'poi-old-cafe',
    name: { ja: '北カフェ', en: 'North Cafe' },
    levelId: 'L2_OLD',
    x: 42.5,
    y: -18.75,
    z: 5.2,
  });
  store.saveOrUpdate({
    stationId: 'station-alpha',
    poiId: oldPoi.id,
    levelId: oldPoi.levelId,
    eastM: oldPoi.x,
    northM: oldPoi.y,
    upM: oldPoi.z,
    name: 'Meeting Cafe',
  });

  // Updated package: `poi-old-cafe` disappeared AND `L2_OLD` was replaced by `L2_NEW` at zM = 5.5.
  const refreshedStation = makeStation(
    'station-alpha',
    [makePoi({ id: 'poi-new-gate', levelId: 'L1_NEW', x: 0, y: 0, z: 0 })],
    [
      { levelId: 'B1_NEW', ordinal: -1, shortName: 'B1F', name: { ja: 'B1F', en: 'B1F' }, zM: -5.0 },
      { levelId: 'L1_NEW', ordinal: 0, shortName: '1F', name: { ja: '1F', en: '1F' }, zM: 0.0 },
      { levelId: 'L2_NEW', ordinal: 1, shortName: '2F', name: { ja: '2F', en: '2F' }, zM: 5.5 },
    ],
  );

  const resolvedList = resolveSpotsForStation(store.all(), refreshedStation);
  assert.equal(resolvedList.length, 1, 'stale spot must NOT be dropped');
  const resolved = resolvedList[0];
  assert.equal(resolved.poi, null);
  assert.equal(resolved.isStalePoiFallback, true);
  assert.equal(resolved.spot.name, 'Meeting Cafe');
  assert.equal(resolved.resolvedLevelId, 'L2_NEW', 'nearest elevation floor chosen when levelId changed');
  assert.equal(resolved.floorShortName, '2F');
  assert.equal(resolved.eastM, 42.5);
  assert.equal(resolved.northM, -18.75);
  assert.equal(resolved.upM, 5.2);

  // Routable as both route origin AND route destination via coordinate LocationInput.
  const loc = resolvedSpotToLocation(resolved);
  assert.deepEqual(loc, { x: 42.5, y: -18.75, level_id: 'L2_NEW' });
}

// 4. Star marker emission (`map.set_markers`): includes saved spots alongside designated pins and never clobbers category result pins (`map.set_result_set`).
{
  const storage = new InMemorySpotStorage();
  let seq = 0;
  const store = new MySpotStore(storage, { now: () => 3000, idGenerator: () => `spot-m-${++seq}` });
  const poi = makePoi({ id: 'poi-gate', levelId: 'L1', x: 10, y: 20, z: 0 });
  const station = makeStation('station-alpha', [poi]);

  store.saveOrUpdate({
    stationId: 'station-alpha',
    poiId: poi.id,
    levelId: 'L1',
    eastM: 10,
    northM: 20,
    upM: 0,
    name: 'Main Gate',
  });
  store.saveOrUpdate({
    stationId: 'station-alpha',
    poiId: 'poi-gone',
    levelId: 'L2',
    eastM: -4,
    northM: 8,
    upM: 5.5,
    name: 'Old Spot',
  });

  const resolvedSpots = store.list('station-alpha').map((s) => resolveMySpot(s, station));
  const markers = buildMapMarkers({
    mode: 'detail',
    routeFrom: 'here',
    routeTo: null,
    fromMapPin: null,
    toMapPin: null,
    selectedMapPoint: { levelId: 'L1', x: 1, y: 2 },
    savedSpots: resolvedSpots,
  });

  // Designated point (id 3) + 2 saved spot star markers (ids 100, 101).
  assert.equal(markers.length, 3);
  assert.deepEqual(markers[0], { id: 3, class: 'designated_point', level_id: 'L1', east_m: 1, north_m: 2 });
  assert.equal(markers[1].id, MARKER_SAVED_SPOT_BASE);
  assert.equal(markers[1].class, 'saved_spot');
  assert.equal(markers[2].id, MARKER_SAVED_SPOT_BASE + 1);
  assert.equal(markers[2].class, 'saved_spot');
  assert.ok(markers.some((m) => m.class === 'saved_spot' && m.level_id === 'L2' && m.east_m === -4 && m.north_m === 8));
  assert.ok(markers.some((m) => m.class === 'saved_spot' && m.level_id === 'L1' && m.east_m === 10 && m.north_m === 20));

  // Verify limit message covers all 5 languages.
  for (const lang of ['ja', 'en', 'zh-Hant', 'zh-Hans', 'ko'] as const) {
    assert.ok(MY_SPOTS_LIMIT_MESSAGE[lang]?.includes('10'), `limit message for ${lang} should mention 10`);
  }
}

console.log('check-my-spots: all assertions passed');
