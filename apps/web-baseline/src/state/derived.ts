import { useMemo } from 'react';
import { buildGuidance, type GuidedRoute, type RouteStep } from '../domain/guidance.ts';
import { costsFrom, findRoute } from '../domain/routing.ts';
import { searchPois } from '../domain/search.ts';
import { baseLikes, chipOf, hasLargeBay, opensEarly } from '../domain/taxonomy.ts';
import type { L10n, Poi, Station } from '../domain/types.ts';
import { useApp, type Filters, type MapPin, type ResultsFor, type RouteEndpoint, type SortKey } from './store.ts';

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

/** An endpoint that cannot be resolved right now: unset, "here" with no position fix, or "map" with no pin. */
const unresolved = (ep: RouteEndpoint | null, pin: MapPin | null, hasPosition: boolean) => !ep || (ep === 'here' && !hasPosition) || (ep === 'map' && !pin);

/** Which end of the journey the planner still has to ask for. */
export function useRouteNeeds(): { origin: boolean; destination: boolean } {
  const routeFrom = useApp((s) => s.routeFrom);
  const routeTo = useApp((s) => s.routeTo);
  const fromMapPin = useApp((s) => s.fromMapPin);
  const toMapPin = useApp((s) => s.toMapPin);
  const hasPosition = useHasPosition();
  return { origin: unresolved(routeFrom, fromMapPin, hasPosition), destination: unresolved(routeTo, toMapPin, hasPosition) };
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
  return { ja: `マップ上の地点（${f}）`, en: `Point on map (${f})` };
}

/** The design's route blue (Icon/Map/Primary); the walked part settles to its pale tint. */
export const ROUTE_COLOR = { main: 0x0082d9, done: 0x9ccbee } as const;

export interface PlannedRoute {
  fromNodeId: number;
  toNodeId: number;
  to: Poi | null;
  toName: L10n;
  origin: Poi | null;
  originName: L10n;
  /** Null when no path satisfies the chosen options — the UI then says so; it never substitutes. */
  route: GuidedRoute | null;
  /** Why there is no route: step-free was asked for and a lift on the way is out of service. */
  needsAssistance: boolean;
  /** An outage changed this journey: the lift it would have used, and the one it uses now. */
  detour: { blockedId: string; via?: string } | null;
}

let routeMemo: { key: string; station: Station; value: PlannedRoute } | null = null;

export function usePlannedRoute(): PlannedRoute | null {
  const station = useApp((s) => s.station);
  const routeTo = useApp((s) => s.routeTo);
  const routeFrom = useApp((s) => s.routeFrom);
  const fromMapPin = useApp((s) => s.fromMapPin);
  const toMapPin = useApp((s) => s.toMapPin);
  const hereNodeId = useApp((s) => s.hereNodeId);
  const blocked = useApp((s) => s.blocked);
  const stepFree = useApp((s) => s.stepFree);
  const indoor = useApp((s) => s.indoor);
  const hasPosition = useHasPosition();
  return useMemo(() => {
    if (unresolved(routeTo, toMapPin, hasPosition) || unresolved(routeFrom, fromMapPin, hasPosition)) return null;
    const resolve = (ep: RouteEndpoint, pin: MapPin | null) => {
      if (ep === 'here') return { nodeId: hereNodeId, poi: null, name: HERE_NAME };
      if (ep === 'map') return pin ? { nodeId: pin.nodeId, poi: null, name: mapPinName(station, pin.levelId) } : null;
      const poi = station.pois.find((p) => p.id === ep) ?? null;
      return poi ? { nodeId: poi.nodeId, poi, name: poi.name } : null;
    };
    const from = resolve(routeFrom, fromMapPin);
    const to = resolve(routeTo!, toMapPin);
    if (!from || !to) return null;

    const key = `${from.nodeId}>${to.nodeId}|${from.name.en}|${to.name.en}|${stepFree}|${indoor}|${blocked.join('|')}`;
    if (routeMemo && routeMemo.station === station && routeMemo.key === key) return routeMemo.value;

    const profile = stepFree ? 'stepfree' : 'fastest';
    const solve = (blockedIds: string[]) => findRoute(station.graph, from.nodeId, to.nodeId, { profile, indoor, blocked: new Set(blockedIds) });
    const path = solve(blocked);
    const route = path && path.hops.length ? buildGuidance(station, path, to.name, from.name) : null;

    // What the journey would have been with everything in service tells an outage's real effect.
    let needsAssistance = false;
    let detour: PlannedRoute['detour'] = null;
    if (blocked.length) {
      const clear = solve([]);
      const lost = clear?.hops.map((h) => h.edge.connectorId).find((id) => id && blocked.includes(id));
      if (lost) {
        if (!route) needsAssistance = stepFree;
        else {
          const clearElevators = new Set(
            clear!.hops.filter((h) => h.edge.connector === 'elevator' && h.edge.connectorId).map((h) => h.edge.connectorId!),
          );
          const routeElevators = route.summary.connectors.filter((c) => c.kind === 'elevator' && c.connectorId);
          const via =
            routeElevators.find((c) => !clearElevators.has(c.connectorId!))?.connectorId ??
            (stepFree ? routeElevators[0]?.connectorId : undefined);
          detour = { blockedId: lost, via };
        }
      }
    }
    const value: PlannedRoute = { fromNodeId: from.nodeId, toNodeId: to.nodeId, to: to.poi, toName: to.name, origin: from.poi, originName: from.name, route, needsAssistance, detour };
    routeMemo = { key, station, value };
    return value;
  }, [station, routeTo, routeFrom, fromMapPin, toMapPin, hereNodeId, blocked, stepFree, indoor, hasPosition]);
}

/** The route on the map right now, or null. */
export function useActiveRoute(): GuidedRoute | null {
  const planned = usePlannedRoute();
  const showing = useApp((s) => s.mode === 'route');
  return showing ? (planned?.route ?? null) : null;
}

/* ───────────────────────── the guidance list ────────────────────────── */

export type GuideRow =
  | { type: 'floor'; levelId: string }
  | {
      type: 'step';
      /** Index into `route.steps` of the step this row stands for. */
      index: number;
      step: RouteStep;
      /** Distance walked from the origin when this row begins. */
      atM: number;
    };

/**
 * The floor-divided list: where you start, every gate and every change of level, where you
 * arrive. Plain walking is not listed — it is the distance printed between two rows.
 */
export function guideRows(route: GuidedRoute): GuideRow[] {
  const rows: GuideRow[] = [];
  let level: string | null = null;
  let walked = 0;
  route.steps.forEach((step, index) => {
    const atM = walked;
    walked = step.cumulativeM;
    if (step.kind === 'walk') return;
    if (step.levelId !== level) {
      level = step.levelId;
      rows.push({ type: 'floor', levelId: level });
    }
    rows.push({ type: 'step', index, step, atM });
    // A connector lands on another floor; the next row is listed under it.
    if (step.toLevelId && step.toLevelId !== level) {
      level = step.toLevelId;
      rows.push({ type: 'floor', levelId: level });
    }
  });
  return rows;
}

/* ───────────────────────── result lists ─────────────────────────────── */

export function applyFilters(pois: Poi[], f: Filters): Poi[] {
  return pois.filter((p) => {
    if (f.zone && p.zone !== f.zone) return false;
    if (f.early && !opensEarly(p)) return false;
    if (f.large && !hasLargeBay(p)) return false;
    return true;
  });
}

export function likesOf(p: Poi, liked: string[]): number {
  return baseLikes(p) + (liked.includes(p.id) ? 1 : 0);
}

export function poisFor(station: Station, r: ResultsFor, saved: string[], locale: 'ja' | 'en', costOf: (p: Poi) => number): Poi[] {
  if (r.type === 'keyword') return searchPois(station.pois, r.q, locale, costOf).map((h) => h.poi);
  if (r.key === 'myspot') return saved.map((id) => station.pois.find((p) => p.id === id)).filter((p): p is Poi => !!p);
  const chip = chipOf(r.key);
  return chip ? station.pois.filter((p) => chip.match(p)) : [];
}

/** Which sorts make sense: "likes" only where places carry likes, "nearest" only with a position. */
export function sortsFor(pois: Poi[], hasPosition: boolean): SortKey[] {
  const sorts: SortKey[] = [];
  if (pois.some((p) => baseLikes(p) > 0)) sorts.push('likes');
  if (hasPosition) sorts.push('near');
  return sorts;
}

/** The list the sheet shows — shared by the sheet and the map pins. */
export function useResults(): { all: Poi[]; list: Poi[]; sorts: SortKey[]; sort: SortKey | null } {
  const station = useApp((s) => s.station);
  const resultsFor = useApp((s) => s.resultsFor);
  const filters = useApp((s) => s.filters);
  const sort = useApp((s) => s.sort);
  const saved = useApp((s) => s.saved);
  const liked = useApp((s) => s.liked);
  const locale = useApp((s) => s.locale);
  const costOf = useCostOf();
  const hasPosition = useHasPosition();
  return useMemo(() => {
    if (!resultsFor) return { all: [], list: [], sorts: [], sort: null };
    const all = poisFor(station, resultsFor, saved, locale, costOf);
    const sorts = sortsFor(all, hasPosition);
    const by = sorts.includes(sort) ? sort : (sorts[0] ?? null);
    const list = applyFilters(all, filters);
    // Keyword results arrive in relevance order and saved places in the order they were saved.
    if (by === 'likes') list.sort((a, b) => likesOf(b, liked) - likesOf(a, liked) || costOf(a) - costOf(b));
    else if (by === 'near') list.sort((a, b) => costOf(a) - costOf(b));
    return { all, list, sorts, sort: by };
  }, [station, resultsFor, filters, sort, saved, liked, locale, costOf, hasPosition]);
}

export function floorOf(station: Station, levelId: string) {
  return station.floors.find((f) => f.levelId === levelId);
}

export function floorShort(station: Station, levelId: string): string {
  return floorOf(station, levelId)?.shortName ?? '';
}

/** The name a saved place goes by: the one its owner typed, else its own. */
export function spotName(p: Poi, savedNames: Record<string, string>, locale: 'ja' | 'en'): string {
  return savedNames[p.id]?.trim() || p.name[locale];
}
