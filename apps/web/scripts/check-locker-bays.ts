import assert from 'node:assert/strict';
import { hydrateStationLockers, synthesizeLockerInfo } from '../src/data/lockerTelemetry.ts';
import {
  baysLabel,
  DEMO_DATA_LABEL,
  LOCKER_BAYS_TITLE,
  LOCKER_SIZE_LABEL,
  lockerBaysBlock,
  lockerDetail,
  totalBaysLabel,
} from '../src/domain/lockerBays.ts';
import type { Poi, Station } from '../src/domain/types.ts';
import { LANGS } from '../src/i18n/lang.ts';
import { emptyStation, lockerBaysOf } from '../src/wasm/stationAdapter.ts';

// 1. `locker_bays` from the core POI JSON: whole positive counts kept, none at all means no bays.
assert.deepEqual(lockerBaysOf({ small: 3, medium: 0, large: 1 }), { small: 3, medium: 0, large: 1 });
assert.equal(lockerBaysOf(null), undefined);
assert.equal(lockerBaysOf(undefined), undefined);
assert.equal(lockerBaysOf({ small: 0, medium: 0, large: 0 }), undefined);
assert.deepEqual(lockerBaysOf({ small: -2, medium: 1.5, large: 2 }), { small: 0, medium: 0, large: 2 });

// 2. Bays by size: sizes without a bay are left out, the total is their sum.
assert.deepEqual(lockerBaysBlock({ small: 3, medium: 0, large: 1 }), {
  rows: [
    { size: 'S', bays: 3 },
    { size: 'L', bays: 1 },
  ],
  total: 4,
});
assert.equal(lockerBaysBlock(undefined), null);

const locker: Poi = {
  id: 'poi-lockers',
  category: 'locker',
  kind: { ja: 'コインロッカー', en: 'Coin locker' },
  name: { ja: 'コインロッカー', en: 'Coin Lockers' },
  levelId: 'level-1f',
  x: 0,
  y: 0,
  z: 0,
  nodeId: 1,
  zone: 'unpaid',
  priority: 74,
  lockerBays: { small: 3, medium: 0, large: 1 },
};
const station: Station = { ...emptyStation(), pois: [locker] };

// 3. Release build: no availability is simulated, hydrated or handed to the sheet; bay counts still are.
const released = hydrateStationLockers(station, undefined, undefined, false);
assert.equal(released, station, 'release build leaves the station untouched');
assert.equal(released.pois[0].locker, undefined, 'release build simulates no availability');
const releaseDetail = lockerDetail(released.pois[0], false);
assert.equal(releaseDetail.demo, null, 'release detail has no availability');
assert.deepEqual(releaseDetail.bays?.rows.map((r) => [r.size, r.bays]), [['S', 3], ['L', 1]]);
// Even a POI that somehow carries availability never shows it in a release build.
assert.equal(lockerDetail({ ...locker, locker: synthesizeLockerInfo(locker.id) }, false).demo, null);

// 4. Dev build: simulated availability, deterministic per POI, beside the same bay facts.
const dev = hydrateStationLockers(station, undefined, undefined, true);
const devDetail = lockerDetail(dev.pois[0], true);
assert.ok(devDetail.demo && devDetail.demo.rows.length > 0, 'dev build simulates availability');
assert.deepEqual(devDetail.demo, synthesizeLockerInfo(locker.id));
assert.deepEqual(devDetail.bays, releaseDetail.bays);

// 5. Every label ships all five languages.
for (const lang of LANGS) {
  for (const label of [LOCKER_BAYS_TITLE, DEMO_DATA_LABEL, ...Object.values(LOCKER_SIZE_LABEL)]) {
    assert.ok(label[lang]?.trim(), `${label.en} for ${lang}`);
  }
  assert.ok(baysLabel(2, lang).includes('2') && totalBaysLabel(4, lang).includes('4'));
}
assert.equal(totalBaysLabel(4, 'ja'), '合計 4台');
assert.equal(baysLabel(1, 'en'), '1 bay');

console.log('check-locker-bays: ok');
