import assert from 'node:assert/strict';
import type { Poi } from '../src/domain/types.ts';
import { effectiveSort, sortPois, sortsFor } from '../src/state/derived.ts';
import {
  APPROXIMATE_ACCURACY_M,
  COMPASS_THRESHOLD_RAD,
  derivePositionStatus,
  isCompassVisible,
  LOW_FLOOR_CONFIDENCE,
  needsExplicitStart,
  shouldShowWalkingTimes,
  sortPoisByName,
} from '../src/state/positionState.ts';
import { useApp } from '../src/state/store.ts';
import { knzRuntime } from '../src/wasm/runtime.ts';
import { REST_AZIMUTH_3D } from '../src/wasm/types.ts';

// 1. Three explicit position states: none, ambiguous, locked.
assert.equal(derivePositionStatus(false, null), 'none');
assert.equal(derivePositionStatus(false, { zoneAmbiguous: false, accuracyM: 1, floorLocked: true, floorConfidence: 0.99 }), 'none');
assert.equal(derivePositionStatus(true, { zoneAmbiguous: true, accuracyM: 2, floorLocked: true, floorConfidence: 0.95 }), 'ambiguous');
assert.equal(derivePositionStatus(true, { zoneAmbiguous: false, accuracyM: APPROXIMATE_ACCURACY_M + 0.5, floorLocked: true, floorConfidence: 0.95 }), 'ambiguous');
assert.equal(derivePositionStatus(true, { zoneAmbiguous: false, accuracyM: 2, floorLocked: false, floorConfidence: 0.95 }), 'ambiguous');
assert.equal(derivePositionStatus(true, { zoneAmbiguous: false, accuracyM: 2, floorLocked: true, floorConfidence: LOW_FLOOR_CONFIDENCE - 0.1 }), 'ambiguous');
assert.equal(derivePositionStatus(true, { zoneAmbiguous: false, accuracyM: 2.5, floorLocked: true, floorConfidence: 0.92 }), 'locked');

// 2. ?gps=off / No-position honesty branches: hide walking times, sort by name, ask for start.
assert.equal(shouldShowWalkingTimes('none'), false);
assert.equal(shouldShowWalkingTimes('ambiguous'), true);
assert.equal(shouldShowWalkingTimes('locked'), true);

assert.deepEqual(sortsFor('restroom', false), ['name']);
assert.equal(effectiveSort('near', 'restroom', false), 'name');
// Vacancy is simulated (PR-F13): only a dev build offers it. Node has no `import.meta.env`, so pass `isDev`.
assert.deepEqual(sortsFor('locker', false, true), ['vacancy', 'name']);
assert.deepEqual(sortsFor('locker', false, false), ['name']);
assert.deepEqual(sortsFor('locker', true, false), ['near', 'name']);
assert.equal(effectiveSort('near', 'locker', false), 'name');
assert.equal(effectiveSort('near', 'restroom', true), 'near');

assert.equal(needsExplicitStart('here', 'none', false), true, 'route from "here" with no position must ask for start');
assert.equal(needsExplicitStart('here', 'locked', false), false);
assert.equal(needsExplicitStart('poi-gate', 'none', false), false, 'explicit POI start works even with no position');
assert.equal(needsExplicitStart('map', 'none', false), true, 'map start without pin must ask for start');
assert.equal(needsExplicitStart('map', 'none', true), false);

// Without a position every walk cost is unknown; vacancy ties fall back to the localized name.
const lockerPoi = (id: string, en: string, free: number): Poi =>
  ({ id, name: { ja: en, en, 'zh-Hant': en, 'zh-Hans': en, ko: en }, locker: { rows: [{ free }] } }) as unknown as Poi;
assert.deepEqual(
  sortPois([lockerPoi('z', 'Zulu', 3), lockerPoi('a', 'Alpha', 3), lockerPoi('m', 'Mike', 5)], 'vacancy', () => Infinity, 'en').map((p) => p.id),
  ['m', 'a', 'z'],
  'vacancy ties must break on name, not on an unknown distance',
);

const samplePois: Pick<Poi, 'id' | 'name'>[] = [
  { id: 'c', name: { ja: 'カフェ', en: 'Cafe', 'zh-Hant': '咖啡廳', 'zh-Hans': '咖啡厅', ko: '카페' } },
  { id: 'a', name: { ja: '案内所', en: 'Access Desk', 'zh-Hant': '服務台', 'zh-Hans': '服务台', ko: '안내소' } },
  { id: 'b', name: { ja: 'コインロッカー', en: 'Bank ATM', 'zh-Hant': '寄物櫃', 'zh-Hans': '寄存柜', ko: '물품보관함' } },
];
assert.deepEqual(
  sortPoisByName(samplePois, 'en').map((p) => p.id),
  ['a', 'b', 'c'],
  'no-position search/category lists must sort by localized name',
);

// 3. Compass visibility threshold (|azimuth - rest| > 0.05 rad) in 2D and 3D.
assert.equal(isCompassVisible(0, '2d'), false);
assert.equal(isCompassVisible(COMPASS_THRESHOLD_RAD - 0.005, '2d'), false);
assert.equal(isCompassVisible(COMPASS_THRESHOLD_RAD + 0.02, '2d'), true);
assert.equal(isCompassVisible(-(COMPASS_THRESHOLD_RAD + 0.02), '2d'), true);
assert.equal(isCompassVisible(REST_AZIMUTH_3D, '3d'), false);
assert.equal(isCompassVisible(REST_AZIMUTH_3D + COMPASS_THRESHOLD_RAD + 0.02, '3d'), true);

// 4. map.reset_north wiring in KnzWebRuntime.resetNorth.
const mapCalls: Array<{ method: string; payload: string }> = [];
const sessionCalls: Array<{ method: string; payload: string }> = [];
const runtimeAny = knzRuntime as unknown as {
  map: { call: (m: string, p: string) => string } | null;
  session: { call: (m: string, p: string) => string } | null;
  wake: () => void;
};
const prevMap = runtimeAny.map;
const prevSession = runtimeAny.session;
const prevWake = runtimeAny.wake;
try {
  runtimeAny.wake = () => {};
  runtimeAny.map = {
    call(method: string, payload: string) {
      mapCalls.push({ method, payload });
      return '{}';
    },
  };
  runtimeAny.session = {
    call(method: string, payload: string) {
      sessionCalls.push({ method, payload });
      if (method === 'position.confirm_zone') {
        return JSON.stringify({
          estimate: {
            seq: 42,
            tier: 'manual',
            xyz: [1, 2, 0],
            level_id: 'level-1f',
            node_id: 101,
            floor_locked: true,
            floor_confidence: 0.99,
            accuracy_m: 1.5,
            heading_deg: null,
            fence: { package_generation: 1, overlay_revision: 0 },
            relocated: true,
            zone_ambiguous: false,
          },
        });
      }
      return '{}';
    },
  };

  knzRuntime.resetNorth('2d');
  knzRuntime.resetNorth('3d');
  assert.deepEqual(
    mapCalls.map((c) => c.method),
    ['map.reset_north', 'map.reset_north'],
    'resetNorth must invoke map.reset_north on KnzMap',
  );

  // 5. Store: zone_ambiguous -> confirmFixZone -> position.confirm_zone + relocatedSeq bump.
  useApp.setState({
    positionAvailable: true,
    zoneAmbiguous: true,
    zoneDialogOpen: true,
    relocatedSeq: 0,
  });
  useApp.getState().confirmFixZone(true);
  assert.equal(sessionCalls.some((c) => c.method === 'position.confirm_zone' && JSON.parse(c.payload).paid === true), true);
  assert.equal(useApp.getState().zoneAmbiguous, false);
  assert.equal(useApp.getState().zoneDialogOpen, false);
  assert.equal(useApp.getState().relocatedSeq, 1, 'relocated: true estimate must bump relocatedSeq');

  // 6. Store: no-position dialog, toast pill, and positionAvailable toggle.
  useApp.getState().setPositionAvailable(false);
  assert.equal(useApp.getState().positionAvailable, false);
  useApp.getState().openNoPositionDialog();
  assert.equal(useApp.getState().noPositionDialogOpen, true);
  useApp.getState().closeNoPositionDialog();
  assert.equal(useApp.getState().noPositionDialogOpen, false);

  // 7. Clear location goes through a confirm dialog before the fix is dropped.
  useApp.getState().setPositionAvailable(true);
  useApp.setState({ fixModalOpen: true });
  useApp.getState().openClearPositionConfirm();
  assert.equal(useApp.getState().clearPositionConfirmOpen, true);
  assert.equal(useApp.getState().fixModalOpen, false, 'confirm replaces the fix dialog');
  assert.equal(useApp.getState().positionAvailable, true, 'opening the confirm must not clear anything yet');
  useApp.getState().closeClearPositionConfirm();
  assert.equal(useApp.getState().positionAvailable, true, 'cancel keeps the position');
  useApp.getState().openClearPositionConfirm();
  useApp.getState().clearPosition();
  assert.equal(useApp.getState().clearPositionConfirmOpen, false);
  assert.equal(useApp.getState().positionAvailable, false);

  // 8. Alert dialog shows and dismisses.
  useApp.getState().showAlert('Could not load package', 'bad.knznav');
  assert.deepEqual(useApp.getState().alertDialog, { title: 'Could not load package', body: 'bad.knznav' });
  useApp.getState().dismissAlert();
  assert.equal(useApp.getState().alertDialog, null);

  useApp.getState().showToast('North-up');
  const firstToast = useApp.getState().toastMessage;
  assert.ok(firstToast && firstToast.text === 'North-up');
  useApp.getState().clearToast(firstToast.id);
  assert.equal(useApp.getState().toastMessage, null);
} finally {
  runtimeAny.map = prevMap;
  runtimeAny.session = prevSession;
  runtimeAny.wake = prevWake;
}

console.log('OK: Web honesty UX, no-position, zone_ambiguous, compass & map.reset_north checks passed.');
