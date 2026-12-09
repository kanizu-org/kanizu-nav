import assert from 'node:assert/strict';
import test from 'node:test';
import { buildStationFromPackage, mapRustCategory } from './stationAdapter.ts';
import type { PkgInfo, PkgPoi } from './types.ts';

test('generic restroom.wheelchair uses バリアフリートイレ and does not fabricate ostomate or diaper', () => {
  const mapped = mapRustCategory('restroom', 'restroom.wheelchair', null, undefined, true);
  assert.equal(mapped.category, 'restroom');
  assert.deepEqual(mapped.kind, { ja: 'バリアフリートイレ', en: 'Accessible restroom' });
  assert.equal(mapped.accessibleHint, true);
  assert.deepEqual(mapped.restroom, {
    men: true,
    women: true,
    accessible: true,
    diaper: false,
    ostomate: false,
  });

  // Legacy multipurpose raw tag still maps to accessible without deprecated UI copy or fabricated amenities.
  const legacy = mapRustCategory('restroom', 'restroom.multipurpose', null, undefined, false);
  assert.deepEqual(legacy.kind, { ja: 'バリアフリートイレ', en: 'Accessible restroom' });
  assert.equal(legacy.restroom?.accessible, true);
  assert.equal(legacy.restroom?.diaper, false);
  assert.equal(legacy.restroom?.ostomate, false);
});

test('explicitly tagged ostomate and diaper amenities are preserved accurately', () => {
  const subOstomate = mapRustCategory('restroom', 'restroom.wheelchair.ostomate', null, undefined, true);
  assert.equal(subOstomate.restroom?.accessible, true);
  assert.equal(subOstomate.restroom?.ostomate, true);
  assert.equal(subOstomate.restroom?.diaper, false);

  const kwBoth = mapRustCategory(
    'restroom',
    'restroom.wheelchair',
    null,
    undefined,
    true,
    ['オストメイト', 'おむつ替え'],
  );
  assert.equal(kwBoth.restroom?.accessible, true);
  assert.equal(kwBoth.restroom?.ostomate, true);
  assert.equal(kwBoth.restroom?.diaper, true);

  const badgeDiaper = mapRustCategory(
    'restroom',
    'restroom.female',
    null,
    undefined,
    false,
    undefined,
    ['baby'],
  );
  assert.equal(badgeDiaper.restroom?.accessible, false);
  assert.equal(badgeDiaper.restroom?.women, true);
  assert.equal(badgeDiaper.restroom?.men, false);
  assert.equal(badgeDiaper.restroom?.diaper, true);
  assert.equal(badgeDiaper.restroom?.ostomate, false);

  const nursing = mapRustCategory('nursing_room', 'mothersroom', null, undefined, false);
  assert.deepEqual(nursing.kind, { ja: '授乳室・ベビーケア', en: 'Nursing room' });
  assert.equal(nursing.restroom?.accessible, false);
  assert.equal(nursing.restroom?.diaper, true);
  assert.equal(nursing.restroom?.ostomate, false);
});

test('buildStationFromPackage forwards keywords and badges without fabricating amenities', () => {
  const info: PkgInfo = {
    generation: 1,
    schema_version: '1.4',
    station_id: 'synth-station',
    name: { ja: '合成駅', en: 'Synthetic Station' },
    generated_at: '2026-01-01T00:00:00Z',
    content_hash: null,
    levels: [
      {
        level_id: 'level-1f',
        short_name: '1F',
        name: { ja: '1階', en: '1F' },
        ordinal: 0,
        z_m: 0,
        floor: 0,
        in_manifest: true,
      },
    ],
    floors: [
      {
        short_name: '1F',
        z_m: 0,
        canonical_level_id: 'level-1f',
        level_ids: ['level-1f'],
        glb: null,
      },
    ],
    assets: [],
    fare_zones: [],
    counts: { nodes: 2, edges: 1, pois: 2 },
    warnings: [],
  };

  const rawPois: PkgPoi[] = [
    {
      poi_id: 'poi-wc-generic',
      name: { ja: '西トイレ', en: 'West Restroom' },
      category: 'restroom',
      category_raw: 'restroom.wheelchair',
      level_id: 'level-1f',
      node_id: 1,
      xyz: [0, 0, 0],
      lon_lat: [139.7, 35.6],
      icon_id: null,
      fare_zone_id: null,
      accessible: true,
      step_free_reachable: true,
      hidden: false,
    },
    {
      poi_id: 'poi-wc-full',
      name: { ja: '東トイレ', en: 'East Restroom' },
      category: 'restroom',
      category_raw: 'restroom.wheelchair',
      level_id: 'level-1f',
      node_id: 2,
      xyz: [10, 0, 0],
      lon_lat: [139.7, 35.6],
      icon_id: null,
      fare_zone_id: null,
      accessible: true,
      step_free_reachable: true,
      hidden: false,
      keywords: ['オストメイト'],
      badges: ['diaper'],
    },
  ];

  const station = buildStationFromPackage(info, rawPois, [], { source: 'synthetic' });
  const generic = station.pois.find((p) => p.id === 'poi-wc-generic');
  const full = station.pois.find((p) => p.id === 'poi-wc-full');

  assert.ok(generic && full);
  assert.equal(generic.kind.ja, 'バリアフリートイレ');
  assert.notEqual(generic.kind.ja, '多目的トイレ');
  assert.deepEqual(generic.restroom, {
    men: true,
    women: true,
    accessible: true,
    diaper: false,
    ostomate: false,
  });
  assert.deepEqual(full.restroom, {
    men: true,
    women: true,
    accessible: true,
    diaper: true,
    ostomate: true,
  });
});

test('a graph-only level stays off the floor rail but still names itself', async () => {
  const { floorShort } = await import('../state/derived.ts');
  const info: PkgInfo = {
    generation: 1,
    schema_version: '1.4',
    station_id: 'synth-station',
    name: { ja: '合成駅', en: 'Synthetic Station' },
    generated_at: '2026-01-01T00:00:00Z',
    content_hash: null,
    levels: [
      { level_id: 'level-1f', short_name: '1F', name: { ja: '1階', en: '1F' }, ordinal: 0, z_m: 0, floor: 0, in_manifest: true },
      { level_id: 'level-roof', short_name: 'RF', name: { ja: '屋上', en: 'Roof' }, ordinal: 9, z_m: 30, floor: null, in_manifest: false },
    ],
    floors: [{ short_name: '1F', z_m: 0, canonical_level_id: 'level-1f', level_ids: ['level-1f'], glb: null }],
    assets: [],
    fare_zones: [],
    counts: { nodes: 0, edges: 0, pois: 0 },
    warnings: [],
  };
  const station = buildStationFromPackage(info, [], [], { source: 'synthetic' });
  assert.deepEqual(station.floors.map((f) => f.levelId), ['level-1f']);
  assert.equal(floorShort(station, 'level-roof'), 'RF');
  assert.equal(floorShort(station, 'level-1f'), '1F');
});
