import { useMemo } from 'react';
import { clock } from '../lib/clock.ts';
import { isDevBuild } from '../data/aboutContent.ts';
import { BADGE_SEARCH_LIMIT, badgeIndex, type ContentBadge } from '../data/placeContent.ts';
import { lockerFree, openState } from '../domain/format.ts';
import type { GuidedRoute, RouteMetrics } from '../domain/guidance.ts';
import { WALK_SPEED_MPS, type L10n, type Lang, type Poi, type RouteProfile, type Station } from '../domain/types.ts';
import { pickL10n } from '../i18n/lang.ts';
import { formatStr, STR } from '../i18n/strings.ts';
import { knzRuntime, type WalkInfo } from '../wasm/runtime.ts';
import type { LocationInput, RustRouteSuccess } from '../wasm/types.ts';
import { useApp, type CategoryKey, type Filters, type MapPin, type RouteEndpoint, type SortKey } from './store.ts';
import { resolveSpotsForStation, type ResolvedMySpot } from './mySpots.ts';

/* ───────────────────────────── walk costs ───────────────────────────── */

let costMemo: { sceneVersion: number; from: number; key: string; costs: Map<string, WalkInfo> } | null = null;

function getCosts(sceneVersion: number, from: number, blocked: string[], profile: RouteProfile): Map<string, WalkInfo> {
  const key = `${blocked.join('|')}#${profile}`;
  if (costMemo && costMemo.sceneVersion === sceneVersion && costMemo.from === from && costMemo.key === key) {
    return costMemo.costs;
  }
  const costs = knzRuntime.walkCostsFrom(from, profile);
  costMemo = { sceneVersion, from, key, costs };
  return costs;
}

const NO_WALKS: Map<string, WalkInfo> = new Map();

/** With no position fix there is no "here" to walk from, so no costs are computed at all. */
function useWalkMap(): Map<string, WalkInfo> {
  const sceneVersion = useApp((s) => s.sceneVersion);
  const from = useApp((s) => s.hereNodeId);
  const blocked = useApp((s) => s.blocked);
  const profile = useApp((s) => s.profile);
  const hasPosition = useApp((s) => s.positionAvailable);
  return useMemo(
    () => (hasPosition ? getCosts(sceneVersion, from, blocked, profile) : NO_WALKS),
    [hasPosition, sceneVersion, from, blocked, profile],
  );
}

/** Rust's walk to a POI under the active profile: real seconds and metres, zone relation, gate. */
export function useWalkOf(): (poi: Poi) => WalkInfo | undefined {
  const walks = useWalkMap();
  return useMemo(() => (poi: Poi) => walks.get(poi.id), [walks]);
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
  return {
    origin: unresolved(routeFrom, hasPosition, fromMapPin),
    destination: unresolved(routeTo, hasPosition, toMapPin),
  };
}

/**
 * Walking cost from "you are here" to a POI in the app's cost-metre convention
 * (real seconds × WALK_SPEED_MPS, exactly like route previews; Infinity when unreachable),
 * computed by Rust `KnzSession` (`search.query` with `rank_by_walking`).
 */
export function useCostOf(): (poi: Poi) => number {
  const walks = useWalkMap();
  return useMemo(() => (poi: Poi) => walks.get(poi.id)?.costM ?? Infinity, [walks]);
}

/* ─────────────────────────────── routes ─────────────────────────────── */

export const HERE_NAME: L10n = STR.here;

export function useSavedSpots(): ResolvedMySpot[] {
  const station = useApp((s) => s.station);
  const mySpots = useApp((s) => s.mySpots);
  return useMemo(() => resolveSpotsForStation(mySpots, station), [mySpots, station]);
}

export function mapPinName(station: Station, levelId: string, customName?: string): L10n {
  const clean = customName?.trim();
  if (clean) {
    return { ja: clean, en: clean, 'zh-Hant': clean, 'zh-Hans': clean, ko: clean };
  }
  const floor = floorShort(station, levelId);
  return {
    ja: formatStr('mapPinOnFloor', 'ja', { floor }),
    en: formatStr('mapPinOnFloor', 'en', { floor }),
    'zh-Hant': formatStr('mapPinOnFloor', 'zh-Hant', { floor }),
    'zh-Hans': formatStr('mapPinOnFloor', 'zh-Hans', { floor }),
    ko: formatStr('mapPinOnFloor', 'ko', { floor }),
  };
}

export interface RoutePreviewEntry {
  path: RouteMetrics;
  guided: GuidedRoute | null;
}

export interface RouteSet {
  fromLocation: LocationInput;
  toLocation: LocationInput;
  toNodeId: number;
  to: Poi | null;
  toName: L10n;
  origin: Poi | null;
  originName: L10n;
  routes: Record<RouteProfile, RoutePreviewEntry | null>;
  /** Indoor priority found nothing better than the fastest route. */
  indoorSameAsFastest: boolean;
  /** Fastest already avoids every step, so step-free costs nothing extra. */
  stepFreeSameAsFastest: boolean;
  /** Staff assistance POIs reported by Rust when step-free is blocked by outage. */
  staffPoiIds: string[];
}

let routeMemo: { key: string; sceneVersion: number; routeEpoch: number; value: RouteSet } | null = null;
/**
 * The `navSessionId` whose trip the route set was planned for. A guided `route.plan` replaces or ends the
 * core's trip, so a trip plans at most once: on start (or a restart from elsewhere); the core owns its route after.
 */
let routeSetNavSession: number | null = null;

const sameEdges = (a: RoutePreviewEntry | null, b: RoutePreviewEntry | null) =>
  !!a &&
  !!b &&
  a.path.edgeIds.length === b.path.edgeIds.length &&
  a.path.edgeIds.every((e, i) => e === b.path.edgeIds[i]);

function metricsFromSuccess(res: RustRouteSuccess): RouteMetrics {
  return {
    costM: res.duration_s * WALK_SPEED_MPS,
    lengthM: res.distance_m,
    seconds: res.duration_s,
    edgeIds: res.hops.map((h) => h.edge),
  };
}

function getRouteSet(
  sceneVersion: number,
  routeEpoch: number,
  fromLocation: LocationInput,
  origin: Poi | null,
  originName: L10n,
  toLocation: LocationInput,
  to: Poi | null,
  toName: L10n,
  blocked: string[],
  activeProfile: RouteProfile,
  allowStairsPreview: boolean,
  publishToMap: boolean,
): RouteSet {
  const desiredGuidedProfile: RouteProfile =
    activeProfile === 'stepfree' && allowStairsPreview ? 'fastest' : activeProfile;
  const key = `${JSON.stringify(fromLocation)}>${JSON.stringify(toLocation)}|${originName.en}|${toName.en}|${blocked.join('|')}|${desiredGuidedProfile}|${publishToMap}|${routeEpoch}`;
  if (routeMemo && routeMemo.sceneVersion === sceneVersion && routeMemo.routeEpoch === routeEpoch && routeMemo.key === key) {
    return routeMemo.value;
  }

  // Ensure Rust session's user blocks match store state before planning.
  knzRuntime.syncBlockedAssets(blocked);

  const routes: Record<RouteProfile, RoutePreviewEntry | null> = {
    fastest: null,
    stepfree: null,
    indoor: null,
  };
  let staffPoiIds: string[] = [];
  let resolvedToNodeId = to?.nodeId ?? toLocation.node_id ?? 0;

  // Plan the 2 inactive profiles first (guidance: false so they don't overwrite the map's route ribbon),
  // then plan the active profile last with guidance: true so KnzMap displays the exact selected route!
  const allProfiles: RouteProfile[] = ['fastest', 'stepfree', 'indoor'];
  const ordered = [
    ...allProfiles.filter((p) => p !== desiredGuidedProfile),
    desiredGuidedProfile,
  ];

  for (const p of ordered) {
    const isActive = publishToMap && p === desiredGuidedProfile;
    const planned = knzRuntime.planRoute({
      from: fromLocation,
      to: toLocation,
      profile: p,
      originLabel: originName,
      destLabel: toName,
      guidance: isActive,
    });
    if (!planned) continue;
    const { outcome, guided } = planned;
    if (outcome.outcome === 'route') {
      resolvedToNodeId = outcome.destination_node_id;
      routes[p] = {
        path: guided ? guided.path : metricsFromSuccess(outcome),
        guided,
      };
    } else if (outcome.outcome === 'step_free_blocked_by_outage') {
      resolvedToNodeId = outcome.destination_node_id;
      staffPoiIds = outcome.staff_assistance_pois.map((sp) => sp.poi_id);
      routes[p] = null;
    } else {
      resolvedToNodeId = outcome.destination_node_id;
      routes[p] = null;
    }
  }

  const value: RouteSet = {
    fromLocation,
    toLocation,
    toNodeId: resolvedToNodeId,
    to,
    toName,
    origin,
    originName,
    routes,
    indoorSameAsFastest: sameEdges(routes.fastest, routes.indoor),
    stepFreeSameAsFastest: sameEdges(routes.fastest, routes.stepfree),
    staffPoiIds,
  };
  routeMemo = { key, sceneVersion, routeEpoch, value };
  return value;
}

export function useRouteSet(): RouteSet | null {
  const station = useApp((s) => s.station);
  const sceneVersion = useApp((s) => s.sceneVersion);
  const routeTo = useApp((s) => s.routeTo);
  const routeFrom = useApp((s) => s.routeFrom);
  const fromMapPin = useApp((s) => s.fromMapPin);
  const toMapPin = useApp((s) => s.toMapPin);
  const hereNodeId = useApp((s) => s.hereNodeId);
  const blocked = useApp((s) => s.blocked);
  const profile = useApp((s) => s.profile);
  const allowStairsPreview = useApp((s) => s.allowStairsPreview);
  const mode = useApp((s) => s.mode);
  const hasActiveNavRoute = useApp((s) => s.activeNavRoute !== null);
  const navSessionId = useApp((s) => s.navSessionId);
  const showing = mode === 'route' || mode === 'nav';
  const hasPosition = useHasPosition();
  const routeEpoch = knzRuntime.getRouteEpoch();

  return useMemo(() => {
    if (!knzRuntime.hasSession() || !showing) return null;
    // A trip under way keeps the set it started from: a closure, a position fix or a replaced or withdrawn
    // route never re-runs `route.plan` from the origin. The core's route sync shows what it follows instead.
    if (mode === 'nav' && (hasActiveNavRoute || routeSetNavSession === navSessionId)) return routeMemo?.value ?? null;
    routeSetNavSession = mode === 'nav' ? navSessionId : null;
    if (unresolved(routeTo, hasPosition, toMapPin) || unresolved(routeFrom, hasPosition, fromMapPin)) return null;

    const resolve = (ep: RouteEndpoint, pin: MapPin | null) => {
      if (ep === 'here') return { loc: { node_id: hereNodeId } as LocationInput, poi: null, name: HERE_NAME };
      if (ep === 'map') {
        if (!pin) return null;
        const loc: LocationInput =
          pin.nodeId != null
            ? { node_id: pin.nodeId }
            : { x: pin.x, y: pin.y, level_id: pin.levelId };
        return { loc, poi: null, name: mapPinName(station, pin.levelId, pin.name) };
      }
      const poi = station.pois.find((p) => p.id === ep) ?? null;
      return poi ? { loc: { poi_id: poi.id } as LocationInput, poi, name: poi.name } : null;
    };

    const fromR = resolve(routeFrom, fromMapPin);
    const toR = resolve(routeTo!, toMapPin);
    if (!fromR || !toR) return null;

    return getRouteSet(
      sceneVersion,
      routeEpoch,
      fromR.loc,
      fromR.poi,
      fromR.name,
      toR.loc,
      toR.poi,
      toR.name,
      blocked,
      profile,
      allowStairsPreview,
      showing,
    );
  }, [
    station,
    sceneVersion,
    routeEpoch,
    routeTo,
    routeFrom,
    fromMapPin,
    toMapPin,
    hereNodeId,
    blocked,
    profile,
    allowStairsPreview,
    mode,
    hasActiveNavRoute,
    navSessionId,
    showing,
    hasPosition,
  ]);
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
  const mode = useApp((s) => s.mode);
  const activeNavRoute = useApp((s) => s.activeNavRoute);
  const set = useRouteSet();
  const profile = useApp((s) => s.profile);
  const allowStairsPreview = useApp((s) => s.allowStairsPreview);
  const showing = mode === 'route' || mode === 'nav';
  return useMemo(() => {
    // A blocked trip (ADR-05) shows no route, never the preview it started from.
    if (mode === 'nav' && activeNavRoute) return activeNavRoute === 'withdrawn' ? null : activeNavRoute;
    if (!set || !showing) return null;
    const entry = set.routes[profile];
    if (entry?.guided) {
      return { route: entry.guided, profile, stairsPreview: false, tone: profile === 'stepfree' ? 'stepfree' : 'route' };
    }
    if (profile === 'stepfree' && allowStairsPreview && set.routes.fastest?.guided) {
      return { route: set.routes.fastest.guided, profile: 'fastest', stairsPreview: true, tone: 'stairs' };
    }
    return null;
  }, [mode, activeNavRoute, set, profile, allowStairsPreview, showing]);
}

/**
 * Guidance can never outlive its route: navigation with no route to show falls back to the planner,
 * which explains why. A blocked trip (ADR-05) is not one: it stays, with its prompt, for the route
 * that replaces the block.
 */
export function useNavRouteLost(): boolean {
  const mode = useApp((s) => s.mode);
  const withdrawn = useApp((s) => s.activeNavRoute === 'withdrawn');
  const active = useActiveRoute();
  return mode === 'nav' && !active && !withdrawn;
}

export const ROUTE_COLOR: Record<RouteTone, { main: number; done: number; css: string }> = {
  route: { main: 0x1a73e8, done: 0x9abef2, css: 'var(--sn-color-route)' },
  stepfree: { main: 0x17803f, done: 0xa5cfb4, css: 'var(--sn-color-stepfree)' },
  stairs: { main: 0xd07a00, done: 0xe6c48e, css: 'var(--sn-color-warn-fill)' },
};

/* ───────────────────────── category / list results ──────────────────── */

export function applyFilters(
  pois: Poi[],
  f: Filters,
  activeLevel: string,
  now = new Date(clock.now()),
  badges: ReadonlyMap<string, readonly ContentBadge[]> = new Map(),
): Poi[] {
  return pois.filter((p) => {
    if (f.badge && !badges.get(p.id)?.includes(f.badge)) return false;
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

export function sortPois(
  pois: Poi[],
  sort: SortKey,
  costOf: (p: Poi) => number,
  lang: Lang,
  rankOf: (p: Poi) => number = () => 0,
  outOfServiceOf: (p: Poi) => boolean = () => false,
): Poi[] {
  const list = [...pois];
  if (sort === 'name') list.sort((a, b) => pickL10n(a.name, lang).localeCompare(pickL10n(b.name, lang), lang));
  else if (sort === 'vacancy') {
    list.sort(
      (a, b) =>
        (lockerFree(b.locker) ?? -1) - (lockerFree(a.locker) ?? -1) ||
        compareCost(costOf(a), costOf(b)) ||
        pickL10n(a.name, lang).localeCompare(pickL10n(b.name, lang), lang),
    );
  } else {
    // A broken lift never sorts ahead of a working one; then the same side of the fare gates
    // first, however close the other side looks.
    list.sort((a, b) => Number(outOfServiceOf(a)) - Number(outOfServiceOf(b)) || rankOf(a) - rankOf(b) || compareCost(costOf(a), costOf(b)));
  }
  return list;
}

/**
 * "Nearest first" needs a position; without one the list falls back to name order.
 * Vacancy is simulated, so only a dev build sorts by it.
 */
export function sortsFor(category: CategoryKey | null, hasPosition: boolean, isDev: boolean = isDevBuild()): SortKey[] {
  const sorts: SortKey[] = category === 'locker' && isDev ? ['near', 'vacancy', 'name'] : ['near', 'name'];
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

/** The list the category / submitted-search result browser shows — shared by the sheet, map result pins, and floor rail. */
export function useCategoryResults(): Poi[] {
  const station = useApp((s) => s.station);
  const sceneVersion = useApp((s) => s.sceneVersion);
  const active = useApp((s) => s.mode === 'category' || (s.mode === 'detail' && s.returnMode === 'category'));
  const category = useApp((s) => (active ? s.category : null));
  const resultQuery = useApp((s) => (active ? s.resultQuery : null));
  const filters = useApp((s) => s.filters);
  const sort = useApp((s) => s.sort);
  const savedSpots = useSavedSpots();
  const saved = useMemo(() => savedSpots.map((r) => r.poi?.id).filter((id): id is string => Boolean(id)), [savedSpots]);
  const activeLevel = useApp((s) => s.activeLevel);
  const lang = useApp((s) => s.lang);
  const hereNodeId = useApp((s) => s.hereNodeId);
  const profile = useApp((s) => s.profile);
  const costOf = useCostOf();
  const walkOf = useWalkOf();
  const rankOf = useMemo(() => (p: Poi) => walkOf(p)?.rankClass ?? 2, [walkOf]);
  const outOfServiceOf = useMemo(() => (p: Poi) => walkOf(p)?.outOfService ?? false, [walkOf]);
  const hasPosition = useHasPosition();
  const poiById = useMemo(() => new Map(station.pois.map((p) => [p.id, p])), [station]);
  const storeProfiles = useApp((s) => s.storeProfiles);
  const badges = useMemo(() => badgeIndex(storeProfiles), [storeProfiles]);
  return useMemo(() => {
    if (!category && !resultQuery) return [];
    const by = effectiveSort(sort, category, hasPosition);
    const effectiveFilters: Filters = station.hasZones ? filters : { ...filters, zone: null };
    if (category === 'saved') {
      return sortPois(applyFilters(poisOfCategory(station, 'saved', saved), effectiveFilters, activeLevel, undefined, badges), by, costOf, lang);
    }
    if (knzRuntime.hasSession()) {
      const paid: 'paid' | 'free' | null =
        effectiveFilters.zone === 'paid' ? 'paid' : effectiveFilters.zone === 'unpaid' ? 'free' : null;
      const hits = knzRuntime.queryResultSet(
        {
          category,
          text: resultQuery,
          lang,
          levelId: effectiveFilters.thisFloor ? activeLevel : null,
          paid,
          accessibleOnly: effectiveFilters.accessible,
          fromNodeId: hasPosition ? hereNodeId : undefined,
          profile,
          // The badge filter runs on the hits, so it must see every match, not the first 200.
          limit: effectiveFilters.badge ? BADGE_SEARCH_LIMIT : undefined,
        },
        poiById,
      );
      const clientFiltered = hits
        .map((h) => h.poi)
        .filter((p) => {
          if (effectiveFilters.open && openState(p.hours)?.open === false) return false;
          if (effectiveFilters.vacant && (lockerFree(p.locker) ?? 1) <= 0) return false;
          if (effectiveFilters.badge && !badges.get(p.id)?.includes(effectiveFilters.badge)) return false;
          return true;
        });
      return sortPois(clientFiltered, by, costOf, lang, rankOf, outOfServiceOf);
    }
    if (!category) return [];
    return sortPois(applyFilters(poisOfCategory(station, category, saved), effectiveFilters, activeLevel, undefined, badges), by, costOf, lang, rankOf, outOfServiceOf);
  }, [station, sceneVersion, category, resultQuery, filters, sort, saved, lang, costOf, rankOf, outOfServiceOf, activeLevel, hasPosition, hereNodeId, poiById, profile, badges]);
}

export function floorOf(station: Station, levelId: string) {
  const canon = station.levelAlias[levelId] ?? levelId;
  const onRail = station.floors.find((f) => f.levelId === canon);
  if (onRail) return onRail;
  // A level the graph reaches but the manifest leaves out is not a storey.
  // Guidance still names it from the IMDF short name carried on the package.
  return station.offRailLevels?.find((f) => f.levelId === canon || f.levelId === levelId);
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
  return useMemo(() => {
    if (!note || !active || active.stairsPreview || !blocked.includes(note.blockedId)) return null;
    if (note.prevElevators && !note.prevElevators.includes(note.blockedId)) return null;
    const prevSet = new Set(note.prevElevators ?? [note.blockedId]);
    const via = active.route.summary.connectors.find(
      (c) => c.kind === 'elevator' && c.connectorId && !prevSet.has(c.connectorId),
    )?.connectorId;
    return { blockedId: note.blockedId, via };
  }, [note, active, blocked]);
}
