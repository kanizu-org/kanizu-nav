import { useMemo } from 'react';
import { buildGuidance, type GuidedRoute } from '../domain/guidance.ts';
import { lockerFree, openState } from '../domain/format.ts';
import { costsFrom, findRoute } from '../domain/routing.ts';
import type { L10n, Poi, RouteProfile, Station } from '../domain/types.ts';
import { useApp, type CategoryKey, type Filters, type MapPin, type RouteEndpoint, type SortKey } from './store.ts';

/* ───────────────────────────── walk costs ───────────────────────────── */

let costMemo: { station: Station; from: number; key: string; costs: Float64Array } | null = null;

function getCosts(station: Station, from: number, blocked: string[]): Float64Array {
  const key = blocked.join('|');
  if (costMemo && costMemo.station === station && costMemo.from === from && costMemo.key === key) return costMemo.costs;
  const costs = costsFrom(station.graph, from, new Set(blocked));
  costMemo = { station, from, key, costs };
  return costs;
}

/** Whether the app knows where the traveller is. When it does not, no walking time is shown. */
export function useHasPosition(): boolean {
  return useApp((s) => s.positionAvailable);
}

/** An endpoint that cannot be resolved right now: unset, "here" with no fix, or "map" with no pin. */
const unresolved = (ep: RouteEndpoint | null, hasPosition: boolean, pin: MapPin | null) =>
  !ep || (ep === 'here' && !hasPosition) || (ep === 'map' && !pin);

/** Which end of the journey the planner still has to ask for. */
export function useRouteNeeds(): { origin: boolean; destination: boolean } {
  const routeFrom = useApp((s) => s.routeFrom);
  const routeTo = useApp((s) => s.routeTo);
  const fromMapPin = useApp((s) => s.fromMapPin);
  const toMapPin = useApp((s) => s.toMapPin);
  const hasPosition = useHasPosition();
  return { origin: unresolved(routeFrom, hasPosition, fromMapPin), destination: unresolved(routeTo, hasPosition, toMapPin) };
}

/**
 * Walking cost in metres from "you are here" to a POI (Infinity when unreachable).
 * Without a position fix it still orders lists consistently, but callers must not print it.
 */
export function useCostOf(): (poi: Poi) => number {
  const station = useApp((s) => s.station);
  const from = useApp((s) => s.hereNodeId);
  const blocked = useApp((s) => s.blocked);
  return useMemo(() => {
    const costs = getCosts(station, from, blocked);
    return (poi: Poi) => costs[poi.nodeId] ?? Infinity;
  }, [station, from, blocked]);
}

/* ─────────────────────────────── routes ─────────────────────────────── */

export const HERE_NAME: L10n = { ja: '現在地', en: 'Current location' };

export function mapPinName(station: Station, levelId: string): L10n {
  const f = floorShort(station, levelId);
  return { ja: `マップ選択 (${f})`, en: `Map pin (${f})` };
}

export interface RouteSet {
  fromNodeId: number;
  toNodeId: number;
  to: Poi | null;
  toName: L10n;
  origin: Poi | null;
  originName: L10n;
  routes: Record<RouteProfile, GuidedRoute | null>;
  /** Indoor priority found nothing better than the fastest route. */
  indoorSameAsFastest: boolean;
  /** Fastest already avoids every step, so step-free costs nothing extra. */
  stepFreeSameAsFastest: boolean;
}

let routeMemo: { key: string; station: Station; value: RouteSet } | null = null;

const sameHops = (a: GuidedRoute | null, b: GuidedRoute | null) =>
  !!a && !!b && a.path.hops.length === b.path.hops.length && a.path.hops.every((h, i) => h.edge.id === b.path.hops[i].edge.id);

function getRouteSet(
  station: Station,
  fromNodeId: number,
  origin: Poi | null,
  originName: L10n,
  toNodeId: number,
  to: Poi | null,
  toName: L10n,
  blocked: string[],
): RouteSet {
  const key = `${fromNodeId}>${toNodeId}|${originName.en}|${toName.en}|${blocked.join('|')}`;
  if (routeMemo && routeMemo.station === station && routeMemo.key === key) return routeMemo.value;
  const blockedSet = new Set(blocked);
  const solve = (profile: RouteProfile) => {
    const path = findRoute(station.graph, fromNodeId, toNodeId, { profile, blocked: blockedSet });
    return path && path.hops.length ? buildGuidance(station, path, toName, originName) : null;
  };
  const routes = { fastest: solve('fastest'), stepfree: solve('stepfree'), indoor: solve('indoor') };
  const value: RouteSet = {
    fromNodeId,
    toNodeId,
    to,
    toName,
    origin,
    originName,
    routes,
    indoorSameAsFastest: sameHops(routes.fastest, routes.indoor),
    stepFreeSameAsFastest: sameHops(routes.fastest, routes.stepfree),
  };
  routeMemo = { key, station, value };
  return value;
}

export function useRouteSet(): RouteSet | null {
  const station = useApp((s) => s.station);
  const routeTo = useApp((s) => s.routeTo);
  const routeFrom = useApp((s) => s.routeFrom);
  const fromMapPin = useApp((s) => s.fromMapPin);
  const toMapPin = useApp((s) => s.toMapPin);
  const hereNodeId = useApp((s) => s.hereNodeId);
  const blocked = useApp((s) => s.blocked);
  const hasPosition = useHasPosition();
  return useMemo(() => {
    if (unresolved(routeTo, hasPosition, toMapPin) || unresolved(routeFrom, hasPosition, fromMapPin)) return null;
    const resolve = (ep: RouteEndpoint, pin: MapPin | null) => {
      if (ep === 'here') return { nodeId: hereNodeId, poi: null, name: HERE_NAME };
      if (ep === 'map') return pin ? { nodeId: pin.nodeId, poi: null, name: mapPinName(station, pin.levelId) } : null;
      const poi = station.pois.find((p) => p.id === ep) ?? null;
      return poi ? { nodeId: poi.nodeId, poi, name: poi.name } : null;
    };
    const fromR = resolve(routeFrom, fromMapPin);
    const toR = resolve(routeTo!, toMapPin);
    if (!fromR || !toR) return null;
    return getRouteSet(station, fromR.nodeId, fromR.poi, fromR.name, toR.nodeId, toR.poi, toR.name, blocked);
  }, [station, routeTo, routeFrom, fromMapPin, toMapPin, hereNodeId, blocked, hasPosition]);
}

export type RouteTone = 'route' | 'stepfree' | 'stairs';

export interface ActiveRoute {
  route: GuidedRoute;
  profile: RouteProfile;
  /** The user explicitly asked to see a stairs route after step-free came back empty. */
  stairsPreview: boolean;
  tone: RouteTone;
}

/** The route currently on the map, or null — never a silent substitute for a failed profile. */
export function useActiveRoute(): ActiveRoute | null {
  const set = useRouteSet();
  const profile = useApp((s) => s.profile);
  const allowStairsPreview = useApp((s) => s.allowStairsPreview);
  const showing = useApp((s) => s.mode === 'route' || s.mode === 'nav');
  return useMemo(() => {
    if (!set || !showing) return null;
    const route = set.routes[profile];
    if (route) return { route, profile, stairsPreview: false, tone: profile === 'stepfree' ? 'stepfree' : 'route' };
    if (profile === 'stepfree' && allowStairsPreview && set.routes.fastest)
      return { route: set.routes.fastest, profile: 'fastest', stairsPreview: true, tone: 'stairs' };
    return null;
  }, [set, profile, allowStairsPreview, showing]);
}

export const ROUTE_COLOR: Record<RouteTone, { main: number; done: number; css: string }> = {
  route: { main: 0x1a73e8, done: 0x9abef2, css: 'var(--sn-color-route)' },
  stepfree: { main: 0x17803f, done: 0xa5cfb4, css: 'var(--sn-color-stepfree)' },
  stairs: { main: 0xd07a00, done: 0xe6c48e, css: 'var(--sn-color-warn-fill)' },
};

/* ───────────────────────── category / list results ──────────────────── */

export function applyFilters(pois: Poi[], f: Filters, activeLevel: string, now = new Date()): Poi[] {
  return pois.filter((p) => {
    if (f.thisFloor && p.levelId !== activeLevel) return false;
    if (f.zone && p.zone !== f.zone) return false;
    if (f.open && openState(p.hours, now)?.open === false) return false;
    if (f.vacant && (lockerFree(p.locker) ?? 1) <= 0) return false;
    if (f.accessible && !p.accessible) return false;
    return true;
  });
}

export function compareCost(a: number, b: number): number {
  if (a === b) return 0;
  if (!Number.isFinite(a)) return !Number.isFinite(b) ? 0 : 1;
  if (!Number.isFinite(b)) return -1;
  return a - b;
}

export function sortPois(pois: Poi[], sort: SortKey, costOf: (p: Poi) => number, locale: 'ja' | 'en'): Poi[] {
  const list = [...pois];
  if (sort === 'name') list.sort((a, b) => a.name[locale].localeCompare(b.name[locale], locale));
  else if (sort === 'vacancy') list.sort((a, b) => (lockerFree(b.locker) ?? -1) - (lockerFree(a.locker) ?? -1) || compareCost(costOf(a), costOf(b)));
  else list.sort((a, b) => compareCost(costOf(a), costOf(b)));
  return list;
}

/** "Nearest first" needs a position; without one the list falls back to name order. */
export function sortsFor(category: CategoryKey | null, hasPosition: boolean): SortKey[] {
  const sorts: SortKey[] = category === 'locker' ? ['near', 'vacancy', 'name'] : ['near', 'name'];
  return hasPosition ? sorts : sorts.filter((s) => s !== 'near');
}

export function effectiveSort(sort: SortKey, category: CategoryKey | null, hasPosition: boolean): SortKey {
  const sorts = sortsFor(category, hasPosition);
  return sorts.includes(sort) ? sort : sorts[sorts.length - 1];
}

export function poisOfCategory(station: Station, category: CategoryKey, saved: string[]): Poi[] {
  if (category === 'saved') return saved.map((id) => station.pois.find((p) => p.id === id)).filter((p): p is Poi => !!p);
  return station.pois.filter((p) => p.category === category);
}

/** The list the category browser shows — shared by the sheet, the markers and the floor rail. */
export function useCategoryResults(): Poi[] {
  const station = useApp((s) => s.station);
  const category = useApp((s) => (s.mode === 'category' ? s.category : null));
  const filters = useApp((s) => s.filters);
  const sort = useApp((s) => s.sort);
  const saved = useApp((s) => s.saved);
  const activeLevel = useApp((s) => s.activeLevel);
  const locale = useApp((s) => s.locale);
  const costOf = useCostOf();
  const hasPosition = useHasPosition();
  return useMemo(() => {
    if (!category) return [];
    const by = effectiveSort(sort, category, hasPosition);
    return sortPois(applyFilters(poisOfCategory(station, category, saved), filters, activeLevel), by, costOf, locale);
  }, [station, category, filters, sort, saved, locale, costOf, activeLevel, hasPosition]);
}

export function floorOf(station: Station, levelId: string) {
  return station.floors.find((f) => f.levelId === levelId);
}

export function floorShort(station: Station, levelId: string): string {
  return floorOf(station, levelId)?.shortName ?? '';
}

/**
 * Non-null only when an outage really changed the journey on screen — the banner must
 * never claim "rerouted" for a lift this route was not going to use anyway.
 */
export function useRerouteInfo(active: ActiveRoute | null): { blockedId: string; via?: string } | null {
  const note = useApp((s) => s.rerouteNote);
  const blocked = useApp((s) => s.blocked);
  const station = useApp((s) => s.station);
  const set = useRouteSet();
  return useMemo(() => {
    if (!note || !active || active.stairsPreview || !set || !blocked.includes(note.blockedId)) return null;
    const without = findRoute(station.graph, set.fromNodeId, set.toNodeId, {
      profile: active.profile,
      blocked: new Set(blocked.filter((b) => b !== note.blockedId)),
    });
    if (!without?.hops.some((h) => h.edge.connectorId === note.blockedId)) return null;
    const prevElevators = new Set(
      without.hops.filter((h) => h.edge.connector === 'elevator' && h.edge.connectorId).map((h) => h.edge.connectorId!),
    );
    const via = active.route.summary.connectors.find((c) => c.kind === 'elevator' && c.connectorId && !prevElevators.has(c.connectorId))?.connectorId;
    return { blockedId: note.blockedId, via };
  }, [note, active, set, blocked, station]);
}
