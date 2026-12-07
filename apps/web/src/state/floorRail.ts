/**
 * The floor rail's arithmetic, kept apart from React so it can be checked on its own
 * (`npm run test:routing`) and mirrored one for one by the Android (`FloorRailModel.kt`)
 * and iOS (`FloorRailModel.swift`) shells.
 *
 * - Up to {@link RAIL_COMPACT_ABOVE} storeys the rail shows every floor, as it always has.
 * - Above that it shows a window of {@link RAIL_WINDOW} whole pills around the active floor,
 *   with steppers that carry what lies past either end (a route dot, a result count), an
 *   ordinal-gap divider where the window skips storeys (`7F ⋯ 28F`), and a button that opens
 *   every floor at once in a grouped grid.
 * - In 3D the map shows the active storey alone (`single_floor`, the default) or "All floors"
 *   (`stack`): the active storey over up to {@link STACK_WINDOW} − 1 below it, which the rail
 *   brackets.
 */

/** Which storeys 3D shows around the active one (`map.set_cutaway_mode`). */
export type CutawayMode = 'single_floor' | 'stack';

/** The rail shows every floor up to this many storeys (legacy compact window helper). */
export const RAIL_COMPACT_ABOVE = 7;
/** Whole pills in the compact rail's window (legacy compact window helper). */
export const RAIL_WINDOW = 5;
/** The rail shows every floor at natural height up to this many storeys; above it, it scrolls. */
export const RAIL_SCROLL_ABOVE = 6;
/** Visible rows in the bounded scroll viewport (5 full pills + a half-row peek). */
export const RAIL_VISIBLE_ROWS = 5.5;
/** Most storeys "All floors" stacks: the active one and four below (`knz_scene::scene::STACK_WINDOW`). */
export const STACK_WINDOW = 5;
/** The spread "All floors" opens at (`knz_scene::scene::DEFAULT_EXPLODE`). */
export const DEFAULT_EXPLODE = 1.4;
export const EXPLODE_MAX_SHORT = 2.2;
export const EXPLODE_MAX_TALL = 1.15;

/** The widest spread `storeys` stacked storeys allow: `knz_scene::scene::explode_max`. */
export function explodeMax(storeys: number): number {
  const t = Math.max(0, storeys - 1) / (STACK_WINDOW - 1);
  return Math.min(EXPLODE_MAX_SHORT, Math.max(EXPLODE_MAX_TALL, EXPLODE_MAX_SHORT - (EXPLODE_MAX_SHORT - EXPLODE_MAX_TALL) * t));
}

export interface RailFloor {
  levelId: string;
  ordinal: number;
}

/** Distinct ordinals among `floors` at or below `activeLevel`'s, capped at {@link STACK_WINDOW}. */
export function stackStoreys(floors: readonly RailFloor[], activeLevel: string): number {
  const active = floors.find((f) => f.levelId === activeLevel);
  if (!active) return 1;
  const ordinals = new Set(floors.filter((f) => f.ordinal <= active.ordinal).map((f) => f.ordinal));
  return Math.min(STACK_WINDOW, Math.max(1, ordinals.size));
}

/** The spread the map draws: `1` for a single floor, else the request within {@link explodeMax}. */
export function effectiveExplode(requested: number, mode: CutawayMode, storeys: number): number {
  if (mode === 'single_floor') return 1;
  return Math.min(Math.max(1, requested), explodeMax(storeys));
}

/** The level ids "All floors" stacks under `activeLevel`, the active one included. */
export function stackedLevels(floors: readonly RailFloor[], activeLevel: string): Set<string> {
  const active = floors.find((f) => f.levelId === activeLevel);
  if (!active) return new Set();
  const ordinals = [...new Set(floors.filter((f) => f.ordinal <= active.ordinal).map((f) => f.ordinal))].sort((a, b) => b - a).slice(0, STACK_WINDOW);
  const keep = new Set(ordinals);
  return new Set(floors.filter((f) => keep.has(f.ordinal)).map((f) => f.levelId));
}

export interface RailWindow {
  /** First floor shown, an index into the top-down list. */
  start: number;
  /** One past the last floor shown. */
  end: number;
  /** True when the rail shows a window rather than every floor. */
  compact: boolean;
}

/**
 * The floors the rail shows: all of them up to {@link RAIL_COMPACT_ABOVE}, else a window of
 * `size` whole pills centred on `activeIndex` (moved `offset` floors by the steppers), kept
 * inside the list.
 */
export function railWindow(count: number, activeIndex: number, offset = 0, size = RAIL_WINDOW): RailWindow {
  if (count <= RAIL_COMPACT_ABOVE) return { start: 0, end: count, compact: false };
  const centre = Math.max(0, activeIndex) + offset;
  const start = Math.min(Math.max(0, centre - Math.floor(size / 2)), count - size);
  return { start, end: start + size, compact: true };
}

/** How far the steppers can move a window centred on `activeIndex`, as `[min, max]` offsets. */
export function offsetRange(count: number, activeIndex: number, size = RAIL_WINDOW): [number, number] {
  if (count <= RAIL_COMPACT_ABOVE) return [0, 0];
  const half = Math.floor(size / 2);
  return [half - activeIndex, count - size + half - activeIndex];
}

export type RailEntry = { kind: 'floor'; index: number } | { kind: 'gap'; above: number; below: number };

/**
 * The window's pills, top-down, with a gap divider between two neighbours whose ordinals
 * skip storeys (`28F ⋯ 7F`). A full rail has no dividers: it shows what there is.
 */
export function railEntries(floors: readonly RailFloor[], window: RailWindow): RailEntry[] {
  const out: RailEntry[] = [];
  for (let i = window.start; i < window.end; i++) {
    if (window.compact && i > window.start && Math.abs(floors[i - 1].ordinal - floors[i].ordinal) > 1) {
      out.push({ kind: 'gap', above: i - 1, below: i });
    }
    out.push({ kind: 'floor', index: i });
  }
  return out;
}

export interface OffWindow {
  /** The route touches a floor past this end. */
  route: boolean;
  /** Search results on the floors past this end. */
  count: number;
  /** Floors past this end. */
  floors: number;
}

/** What lies past either end of the window: what each stepper carries as a badge. */
export function offWindow(
  floors: readonly RailFloor[],
  window: RailWindow,
  routeLevels: ReadonlySet<string>,
  counts: ReadonlyMap<string, number>,
): { above: OffWindow; below: OffWindow } {
  const tally = (from: number, to: number): OffWindow => {
    const part = floors.slice(from, to);
    return { route: part.some((f) => routeLevels.has(f.levelId)), count: part.reduce((n, f) => n + (counts.get(f.levelId) ?? 0), 0), floors: part.length };
  };
  return { above: tally(0, window.start), below: tally(window.end, floors.length) };
}

export type FloorGroupKey = 'above' | 'ground' | 'below';

/** Every floor, top-down, grouped for the All floors grid: above ground, ground, below ground. */
export function floorGroups<F extends RailFloor>(floors: readonly F[]): { key: FloorGroupKey; floors: F[] }[] {
  const groups: { key: FloorGroupKey; floors: F[] }[] = [
    { key: 'above', floors: floors.filter((f) => f.ordinal > 0) },
    { key: 'ground', floors: floors.filter((f) => f.ordinal === 0) },
    { key: 'below', floors: floors.filter((f) => f.ordinal < 0) },
  ];
  return groups.filter((g) => g.floors.length > 0);
}

/** Scroll edge fades and off-viewport route/result cues for the scrollable floor rail. */
export interface RailScrollCues {
  canScrollUp: boolean;
  canScrollDown: boolean;
  routeAbove: boolean;
  routeBelow: boolean;
  countAbove: number;
  countBelow: number;
}

/** True when the rail bounds its viewport and pins the All floors grid button. */
export function isScrollableRail(count: number): boolean {
  return count > RAIL_SCROLL_ABOVE;
}

/** Target scrollTop (px) that centres `activeIndex` inside `viewportHeight`. */
export function centeredScrollTop(activeIndex: number, count: number, rowHeight: number, viewportHeight: number): number {
  if (count <= 0 || rowHeight <= 0 || viewportHeight <= 0) return 0;
  const pos = Math.min(Math.max(0, activeIndex), count - 1);
  const maxScroll = Math.max(0, count * rowHeight - viewportHeight);
  const itemCentre = (pos + 0.5) * rowHeight;
  return Math.min(Math.max(0, itemCentre - viewportHeight * 0.5), maxScroll);
}

/** Edge-fade visibility and off-viewport route/result cues for the current scroll position. */
export function scrollCues(
  floors: readonly RailFloor[],
  scrollTop: number,
  viewportHeight: number,
  rowHeight: number,
  routeLevels: ReadonlySet<string>,
  counts: ReadonlyMap<string, number>,
): RailScrollCues {
  if (floors.length === 0 || rowHeight <= 0 || viewportHeight <= 0) {
    return { canScrollUp: false, canScrollDown: false, routeAbove: false, routeBelow: false, countAbove: 0, countBelow: 0 };
  }
  const maxScroll = Math.max(0, floors.length * rowHeight - viewportHeight);
  if (maxScroll <= 1) {
    return { canScrollUp: false, canScrollDown: false, routeAbove: false, routeBelow: false, countAbove: 0, countBelow: 0 };
  }
  const clamped = Math.min(Math.max(0, scrollTop), maxScroll);
  const edgeEpsilon = 2;
  const canScrollUp = clamped > edgeEpsilon;
  const canScrollDown = clamped < maxScroll - edgeEpsilon;
  const firstVisible = Math.min(Math.max(0, Math.floor((clamped + rowHeight * 0.25) / rowHeight)), floors.length);
  const lastVisibleExclusive = Math.min(Math.max(firstVisible, Math.ceil((clamped + viewportHeight - rowHeight * 0.25) / rowHeight)), floors.length);
  const above = canScrollUp ? floors.slice(0, firstVisible) : [];
  const below = canScrollDown ? floors.slice(lastVisibleExclusive) : [];
  return {
    canScrollUp,
    canScrollDown,
    routeAbove: above.some((f) => routeLevels.has(f.levelId)),
    routeBelow: below.some((f) => routeLevels.has(f.levelId)),
    countAbove: above.reduce((n, f) => n + (counts.get(f.levelId) ?? 0), 0),
    countBelow: below.reduce((n, f) => n + (counts.get(f.levelId) ?? 0), 0),
  };
}
