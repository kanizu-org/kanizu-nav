/**
 * Zero-Cargo unit tests for `src/state/floorRail.ts` (both preserved legacy helpers and
 * scrollable rail helpers). Run: `node --experimental-strip-types scripts/check-floor-rail.ts`
 */
import assert from 'node:assert/strict';
import {
  RAIL_SCROLL_ABOVE,
  RAIL_VISIBLE_ROWS,
  centeredScrollTop,
  effectiveExplode,
  explodeMax,
  floorGroups,
  isScrollableRail,
  offWindow,
  offsetRange,
  railEntries,
  railWindow,
  scrollCues,
  stackStoreys,
  stackedLevels,
} from '../src/state/floorRail.ts';

const ords = [30, 29, 28, 7, 6, 5, 4, 3, 2, 1, -1, -2];
const floors = ords.map((o) => ({ levelId: `L${o}`, ordinal: o }));

// Preserved legacy helpers (keep check-routing.ts 100% green).
assert.deepEqual(railWindow(7, 3), { start: 0, end: 7, compact: false });
assert.deepEqual(railWindow(12, 0), { start: 0, end: 5, compact: true });
assert.deepEqual(railWindow(12, 11), { start: 7, end: 12, compact: true });
const mid = railWindow(12, 4);
assert.deepEqual(mid, { start: 2, end: 7, compact: true });
const [lo, hi] = offsetRange(12, 4);
assert.deepEqual(railWindow(12, 4, lo), { start: 0, end: 5, compact: true });
assert.deepEqual(railWindow(12, 4, hi), { start: 7, end: 12, compact: true });
assert.equal(railEntries(floors, mid).filter((e) => e.kind === 'gap').length, 1);
const past = offWindow(floors, mid, new Set(['L30', 'L-2']), new Map([['L29', 2], ['L1', 3], ['L-1', 1]]));
assert.deepEqual(past.above, { route: true, count: 2, floors: 2 });
assert.deepEqual(past.below, { route: true, count: 4, floors: 5 });
assert.deepEqual([...stackedLevels(floors, 'L5')].sort(), ['L1', 'L2', 'L3', 'L4', 'L5']);
assert.equal(stackStoreys(floors, 'L5'), 5);
assert.ok(Math.abs(explodeMax(1) - 2.2) < 1e-9 && Math.abs(explodeMax(5) - 1.15) < 1e-9);
assert.equal(effectiveExplode(2.0, 'single_floor', 2), 1);
assert.equal(effectiveExplode(2.0, 'stack', 5), 1.15);
assert.deepEqual(floorGroups(floors).map((g) => [g.key, g.floors.length]), [['above', 10], ['below', 2]]);

// Scrollable floor rail helpers.
assert.equal(RAIL_SCROLL_ABOVE, 6);
assert.equal(RAIL_VISIBLE_ROWS, 5.5);
assert.equal(isScrollableRail(6), false);
assert.equal(isScrollableRail(7), true);
assert.equal(isScrollableRail(15), true);

const rowHeight = 44;
const viewportHeight = rowHeight * RAIL_VISIBLE_ROWS; // 242
const maxScroll = floors.length * rowHeight - viewportHeight; // 286

assert.equal(centeredScrollTop(0, floors.length, rowHeight, viewportHeight), 0);
assert.equal(centeredScrollTop(floors.length - 1, floors.length, rowHeight, viewportHeight), maxScroll);
assert.equal(centeredScrollTop(5, floors.length, rowHeight, viewportHeight), 121);

const route = new Set(['L30', 'L-2']);
const counts = new Map([
  ['L29', 2],
  ['L-1', 3],
]);

assert.deepEqual(scrollCues(floors, 0, viewportHeight, rowHeight, route, counts), {
  canScrollUp: false,
  canScrollDown: true,
  routeAbove: false,
  routeBelow: true,
  countAbove: 0,
  countBelow: 3,
});
assert.deepEqual(scrollCues(floors, 121, viewportHeight, rowHeight, route, counts), {
  canScrollUp: true,
  canScrollDown: true,
  routeAbove: true,
  routeBelow: true,
  countAbove: 2,
  countBelow: 3,
});
assert.deepEqual(scrollCues(floors, maxScroll, viewportHeight, rowHeight, route, counts), {
  canScrollUp: true,
  canScrollDown: false,
  routeAbove: true,
  routeBelow: false,
  countAbove: 2,
  countBelow: 0,
});

console.log('check-floor-rail: all assertions passed');
