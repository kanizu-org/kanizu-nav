import { clock } from '../lib/clock.ts';
import type { L10n, Poi, Station } from '../domain/types.ts';
import type { LocationInput, RustMarkerInput } from '../wasm/types.ts';

export const MY_SPOTS_STORAGE_KEY = 'kanizu_my_spots_v1';
export const MAX_SPOTS_PER_STATION = 10;
export const MAX_SPOT_NAME_LEN = 40;
export const MARKER_TRANSITION_NEXT_ID = 10;
export const MARKER_TRANSITION_BACK_ID = 11;
export const MARKER_SAVED_SPOT_BASE = 100;
const POINT_MATCH_EPSILON_M = 0.5;

/** Localized limit feedback (5 UI languages) when attempting to save an 11th spot for one station. */
export const MY_SPOTS_LIMIT_MESSAGE: L10n = {
  ja: 'マイスポットは1駅あたり最大10件まで保存できます',
  en: 'You can save up to 10 My Spots per station',
  'zh-Hant': '每個車站最多可收藏 10 個我的收藏',
  'zh-Hans': '每个车站最多可收藏 10 个我的收藏',
  ko: '역당 최대 10개의 내 장소를 저장할 수 있습니다',
};

export interface MySpot {
  id: string;
  stationId: string;
  poiId: string | null;
  levelId: string;
  eastM: number;
  northM: number;
  upM: number;
  name: string;
  createdAtMs: number;
}

export interface SaveSpotInput {
  stationId: string;
  poiId: string | null;
  levelId: string;
  eastM: number;
  northM: number;
  upM: number;
  name: string;
}

export type SaveSpotResult =
  | { status: 'saved'; spot: MySpot }
  | { status: 'updated'; spot: MySpot }
  | { status: 'removed'; spot: MySpot }
  | { status: 'limit_reached'; limit: number };

export interface ResolvedMySpot {
  spot: MySpot;
  poi: Poi | null;
  resolvedLevelId: string;
  floorShortName: string;
  eastM: number;
  northM: number;
  upM: number;
  /** True when the saved spot referenced a POI that no longer exists after a package refresh. */
  isStalePoiFallback: boolean;
}

export interface MySpotStorage {
  getItem(key: string): string | null;
  setItem(key: string, value: string): void;
}

export class BrowserSpotStorage implements MySpotStorage {
  getItem(key: string): string | null {
    try {
      return typeof localStorage !== 'undefined' ? localStorage.getItem(key) : null;
    } catch {
      return null;
    }
  }

  setItem(key: string, value: string): void {
    try {
      if (typeof localStorage !== 'undefined') {
        localStorage.setItem(key, value);
      }
    } catch {
      /* private browsing or storage quota disabled */
    }
  }
}

export class InMemorySpotStorage implements MySpotStorage {
  private readonly map = new Map<string, string>();

  getItem(key: string): string | null {
    return this.map.get(key) ?? null;
  }

  setItem(key: string, value: string): void {
    this.map.set(key, value);
  }
}

/** Trim whitespace and cap at MAX_SPOT_NAME_LEN Unicode code points without splitting surrogate pairs. */
export function sanitizeSpotName(raw: string): string {
  const trimmed = raw.trim();
  if (!trimmed) return '';
  const cps = Array.from(trimmed);
  return cps.length <= MAX_SPOT_NAME_LEN ? trimmed : cps.slice(0, MAX_SPOT_NAME_LEN).join('');
}

function defaultIdGenerator(): string {
  if (typeof crypto !== 'undefined' && typeof crypto.randomUUID === 'function') {
    return crypto.randomUUID();
  }
  return `spot_${clock.now().toString(36)}_${Math.random().toString(36).slice(2, 10)}`;
}

function isValidSpot(value: unknown): value is MySpot {
  if (!value || typeof value !== 'object') return false;
  const r = value as Record<string, unknown>;
  return (
    typeof r.id === 'string' &&
    r.id.length > 0 &&
    typeof r.stationId === 'string' &&
    r.stationId.length > 0 &&
    (r.poiId === null || r.poiId === undefined || typeof r.poiId === 'string') &&
    typeof r.levelId === 'string' &&
    typeof r.eastM === 'number' &&
    Number.isFinite(r.eastM) &&
    typeof r.northM === 'number' &&
    Number.isFinite(r.northM) &&
    typeof r.upM === 'number' &&
    Number.isFinite(r.upM) &&
    typeof r.name === 'string' &&
    typeof r.createdAtMs === 'number' &&
    Number.isFinite(r.createdAtMs)
  );
}

function parseSpots(raw: string | null): MySpot[] {
  if (!raw) return [];
  try {
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return [];
    const seen = new Set<string>();
    const counts = new Map<string, number>();
    const out: MySpot[] = [];
    for (const item of parsed) {
      if (!isValidSpot(item)) continue;
      if (seen.has(item.id)) continue;
      const stationCount = counts.get(item.stationId) ?? 0;
      if (stationCount >= MAX_SPOTS_PER_STATION) continue;
      seen.add(item.id);
      counts.set(item.stationId, stationCount + 1);
      out.push({
        id: item.id,
        stationId: item.stationId,
        poiId: item.poiId ?? null,
        levelId: item.levelId,
        eastM: item.eastM,
        northM: item.northM,
        upM: item.upM,
        name: sanitizeSpotName(item.name) || item.levelId || 'Spot',
        createdAtMs: item.createdAtMs,
      });
    }
    return out;
  } catch {
    return [];
  }
}

export class MySpotStore {
  private readonly storage: MySpotStorage;
  private readonly now: () => number;
  private readonly idGenerator: () => string;
  private spots: MySpot[];

  constructor(
    storage: MySpotStorage = new BrowserSpotStorage(),
    opts?: { now?: () => number; idGenerator?: () => string },
  ) {
    this.storage = storage;
    this.now = opts?.now ?? clock.now;
    this.idGenerator = opts?.idGenerator ?? defaultIdGenerator;
    this.spots = parseSpots(this.storage.getItem(MY_SPOTS_STORAGE_KEY));
  }

  private persist(): void {
    this.storage.setItem(MY_SPOTS_STORAGE_KEY, JSON.stringify(this.spots));
  }

  all(): MySpot[] {
    return [...this.spots];
  }

  list(stationId: string): MySpot[] {
    return this.spots.filter((s) => s.stationId === stationId);
  }

  findById(id: string): MySpot | undefined {
    return this.spots.find((s) => s.id === id);
  }

  findByPoi(stationId: string, poiId: string): MySpot | undefined {
    return this.spots.find((s) => s.stationId === stationId && s.poiId === poiId);
  }

  findByPoint(stationId: string, levelId: string, eastM: number, northM: number): MySpot | undefined {
    return this.spots.find(
      (s) =>
        s.stationId === stationId &&
        s.poiId === null &&
        s.levelId === levelId &&
        Math.hypot(s.eastM - eastM, s.northM - northM) < POINT_MATCH_EPSILON_M,
    );
  }

  /**
   * Save a new spot or update an existing one matching `(stationId, poiId)`.
   * Rejects cleanly with `limit_reached` when the station already has 10 spots.
   */
  saveOrUpdate(input: SaveSpotInput): SaveSpotResult {
    const cleanName = sanitizeSpotName(input.name) || input.levelId || 'Spot';
    if (input.poiId) {
      const idx = this.spots.findIndex((s) => s.stationId === input.stationId && s.poiId === input.poiId);
      if (idx >= 0) {
        const updated: MySpot = {
          ...this.spots[idx],
          levelId: input.levelId,
          eastM: input.eastM,
          northM: input.northM,
          upM: input.upM,
          name: cleanName,
        };
        this.spots = [...this.spots.slice(0, idx), updated, ...this.spots.slice(idx + 1)];
        this.persist();
        return { status: 'updated', spot: updated };
      }
    }

    const stationCount = this.spots.filter((s) => s.stationId === input.stationId).length;
    if (stationCount >= MAX_SPOTS_PER_STATION) {
      return { status: 'limit_reached', limit: MAX_SPOTS_PER_STATION };
    }

    const created: MySpot = {
      id: this.idGenerator(),
      stationId: input.stationId,
      poiId: input.poiId,
      levelId: input.levelId,
      eastM: input.eastM,
      northM: input.northM,
      upM: input.upM,
      name: cleanName,
      createdAtMs: this.now(),
    };
    this.spots = [created, ...this.spots];
    this.persist();
    return { status: 'saved', spot: created };
  }

  /** Toggle a POI in My Spots: removes if already saved, otherwise saves (subject to the 10-spot limit). */
  togglePoi(input: Omit<SaveSpotInput, 'poiId'> & { poiId: string }): SaveSpotResult {
    const existing = this.findByPoi(input.stationId, input.poiId);
    if (existing) {
      this.remove(existing.id);
      return { status: 'removed', spot: existing };
    }
    return this.saveOrUpdate(input);
  }

  /** Toggle a dropped map point in My Spots: removes if already saved (by id or coordinate match), else saves. */
  togglePoint(input: Omit<SaveSpotInput, 'poiId'> & { savedSpotId?: string }): SaveSpotResult {
    const existing =
      (input.savedSpotId ? this.findById(input.savedSpotId) : undefined) ??
      this.findByPoint(input.stationId, input.levelId, input.eastM, input.northM);
    if (existing) {
      this.remove(existing.id);
      return { status: 'removed', spot: existing };
    }
    return this.saveOrUpdate({ ...input, poiId: null });
  }

  /** Rename a saved spot (trimmed & capped at 40 chars). Blank names leave the existing name intact. */
  rename(id: string, newName: string): MySpot | null {
    const idx = this.spots.findIndex((s) => s.id === id);
    if (idx < 0) return null;
    const clean = sanitizeSpotName(newName);
    if (!clean) return this.spots[idx];
    const updated: MySpot = { ...this.spots[idx], name: clean };
    this.spots = [...this.spots.slice(0, idx), updated, ...this.spots.slice(idx + 1)];
    this.persist();
    return updated;
  }

  /** Remove a saved spot by id, returning the removed spot and its former station-scoped index. */
  remove(id: string): { spot: MySpot; index: number } | null {
    const idx = this.spots.findIndex((s) => s.id === id);
    if (idx < 0) return null;
    const target = this.spots[idx];
    const stationIndex = this.list(target.stationId).findIndex((s) => s.id === id);
    this.spots = [...this.spots.slice(0, idx), ...this.spots.slice(idx + 1)];
    this.persist();
    return { spot: target, index: Math.max(0, stationIndex) };
  }

  /** Undo a removal, respecting the per-station 10-spot limit. */
  restore(spot: MySpot, index = 0): boolean {
    if (this.spots.some((s) => s.id === spot.id)) return false;
    const stationSpots = this.list(spot.stationId);
    if (stationSpots.length >= MAX_SPOTS_PER_STATION) return false;
    const clamped = Math.max(0, Math.min(index, stationSpots.length));
    const others = this.spots.filter((s) => s.stationId !== spot.stationId);
    const nextStation = [...stationSpots];
    nextStation.splice(clamped, 0, { ...spot, name: sanitizeSpotName(spot.name) || spot.levelId || 'Spot' });
    this.spots = [...nextStation, ...others];
    this.persist();
    return true;
  }
}

/**
 * Resolve a saved spot's level against the currently loaded station.
 * If the stored `levelId` no longer exists after a package refresh, pick the floor
 * whose elevation `zM` is closest to `spot.upM`.
 */
export function resolveLevelForSpot(spot: MySpot, station: Station): { levelId: string; floorShortName: string } {
  const aliased = station.levelAlias[spot.levelId] ?? spot.levelId;
  const direct = station.floors.find((f) => f.levelId === aliased);
  if (direct) return { levelId: direct.levelId, floorShortName: direct.shortName };

  if (station.floors.length > 0) {
    let best = station.floors[0];
    let bestDiff = Math.abs(best.zM - spot.upM);
    for (let i = 1; i < station.floors.length; i++) {
      const f = station.floors[i];
      const diff = Math.abs(f.zM - spot.upM);
      if (diff < bestDiff) {
        best = f;
        bestDiff = diff;
      }
    }
    return { levelId: best.levelId, floorShortName: best.shortName };
  }

  return { levelId: station.defaultLevelId || spot.levelId, floorShortName: '' };
}

/**
 * Resolve a saved spot against the loaded station.
 * If `spot.poiId` is still present in `station.pois`, links to that POI; otherwise
 * degrades gracefully to a coordinate map point using `(eastM, northM, upM)` and
 * the saved `name` snapshot.
 */
export function resolveMySpot(spot: MySpot, station: Station): ResolvedMySpot {
  const poi = spot.poiId ? station.pois.find((p) => p.id === spot.poiId) ?? null : null;
  if (poi) {
    const canonLevel = station.levelAlias[poi.levelId] ?? poi.levelId;
    const floor = station.floors.find((f) => f.levelId === canonLevel);
    return {
      spot,
      poi,
      resolvedLevelId: floor?.levelId ?? canonLevel,
      floorShortName: floor?.shortName ?? '',
      eastM: Number.isFinite(poi.x) ? poi.x : spot.eastM,
      northM: Number.isFinite(poi.y) ? poi.y : spot.northM,
      upM: Number.isFinite(poi.z) ? poi.z : spot.upM,
      isStalePoiFallback: false,
    };
  }
  const level = resolveLevelForSpot(spot, station);
  return {
    spot,
    poi: null,
    resolvedLevelId: level.levelId,
    floorShortName: level.floorShortName,
    eastM: spot.eastM,
    northM: spot.northM,
    upM: spot.upM,
    isStalePoiFallback: spot.poiId !== null,
  };
}

export function resolveSpotsForStation(spots: readonly MySpot[], station: Station): ResolvedMySpot[] {
  if (!station.meta.id) return [];
  return spots.filter((s) => s.stationId === station.meta.id).map((s) => resolveMySpot(s, station));
}

/** Convert any resolved saved spot (live POI or coordinate fallback) into a Rust `route.plan` LocationInput. */
export function resolvedSpotToLocation(resolved: ResolvedMySpot): LocationInput {
  if (resolved.poi) {
    return { poi_id: resolved.poi.id };
  }
  return {
    x: resolved.eastM,
    y: resolved.northM,
    level_id: resolved.resolvedLevelId,
  };
}

export interface MapMarkerPinLike {
  levelId: string;
  x: number;
  y: number;
}

/**
 * Build the `map.set_markers` payload for Web: combines designated pins (route map pins +
 * selected dropped map point) with star-class markers (`saved_spot`, ids `100..109`) for
 * every saved spot on the active station. Never touches or clobbers `map.set_result_set`.
 */
export function buildMapMarkers(params: {
  mode: string;
  routeFrom: string;
  routeTo: string | null;
  fromMapPin: MapMarkerPinLike | null;
  toMapPin: MapMarkerPinLike | null;
  selectedMapPoint: MapMarkerPinLike | null;
  savedSpots: readonly ResolvedMySpot[];
  transitionMarkers?: readonly RustMarkerInput[];
}): RustMarkerInput[] {
  const markers: RustMarkerInput[] = [];
  if (params.mode === 'route' || params.mode === 'nav') {
    if (params.routeFrom === 'map' && params.fromMapPin) {
      markers.push({
        id: 1,
        class: 'designated_point',
        level_id: params.fromMapPin.levelId,
        east_m: params.fromMapPin.x,
        north_m: params.fromMapPin.y,
      });
    }
    if (params.routeTo === 'map' && params.toMapPin) {
      markers.push({
        id: 2,
        class: 'designated_point',
        level_id: params.toMapPin.levelId,
        east_m: params.toMapPin.x,
        north_m: params.toMapPin.y,
      });
    }
    if (params.transitionMarkers && params.transitionMarkers.length > 0) {
      markers.push(...params.transitionMarkers);
    }
  } else if (params.mode === 'detail' && params.selectedMapPoint) {
    markers.push({
      id: 3,
      class: 'designated_point',
      level_id: params.selectedMapPoint.levelId,
      east_m: params.selectedMapPoint.x,
      north_m: params.selectedMapPoint.y,
    });
  }

  for (let i = 0; i < params.savedSpots.length; i++) {
    const r = params.savedSpots[i];
    if (!r.resolvedLevelId || !Number.isFinite(r.eastM) || !Number.isFinite(r.northM)) continue;
    markers.push({
      id: MARKER_SAVED_SPOT_BASE + i,
      class: 'saved_spot',
      level_id: r.resolvedLevelId,
      east_m: r.eastM,
      north_m: r.northM,
    });
  }

  return markers;
}
