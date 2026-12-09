import type { GuidedRoute, RoutePoint, RouteStep, StepKind, Turn } from '../domain/guidance.ts';
import {
  WALK_SPEED_MPS,
  type CategoryChipInfo,
  type CategoryId,
  type ConnectorKind,
  type ElevatorAsset,
  type Floor,
  type L10n,
  type LevelId,
  type LockerBays,
  type NodeCoord,
  type Poi,
  type RestroomAmenities,
  type Station,
} from '../domain/types.ts';
import type {
  PkgInfo,
  PkgPoi,
  QuickPickItem,
  RustCategoriesResponse,
  RustCategoryChip,
  RustRouteSuccess,
  RustSearchHit,
  RustStep,
} from './types.ts';

/* ─────────────────────────── category mapping ─────────────────────────── */

const KIND_LABELS: Record<CategoryId, L10n> = {
  restroom: { ja: 'トイレ', en: 'Restroom' },
  locker: { ja: 'コインロッカー', en: 'Coin locker' },
  elevator: { ja: 'エレベーター', en: 'Elevator' },
  gate: { ja: '改札', en: 'Ticket gate' },
  food: { ja: 'カフェ・食事', en: 'Cafe & food' },
  shop: { ja: 'ショップ', en: 'Shop' },
  platform: { ja: 'のりば', en: 'Platform' },
  exit: { ja: '出口', en: 'Exit' },
  info: { ja: '案内・サービス', en: 'Information' },
};

const FOOD_NAME_RE =
  /カフェ|cafe|coffee|コーヒー|カレー|curry|すし|寿司|sushi|ぱん|パン|bakery|めん|麺|ラーメン|ramen|noodle|そば|うどん|食堂|レストラン|restaurant|bento|弁当|dining|バー|bar|茶/i;

export interface MappedCategory {
  category: CategoryId;
  kind: L10n;
  restroom?: RestroomAmenities;
  accessibleHint?: boolean;
  priority: number;
}

export function mapRustCategory(
  canonical: string,
  raw: string,
  iconId?: string | null,
  name?: L10n,
  accessible = false,
  keywords?: readonly string[] | null,
  badges?: readonly string[] | null,
): MappedCategory {
  const c = (canonical || '').trim().toLowerCase();
  const r = (raw || '').trim().toLowerCase();
  const ic = (iconId || '').trim().toLowerCase();
  const sub = `${r}.${ic}`;

  const restroomInfo = (): MappedCategory => {
    const tagBag = [c, r, ic, ...(keywords ?? []), ...(badges ?? [])].filter(Boolean).join(' ').toLowerCase();
    const isWheelchair =
      accessible || /wheelchair|accessible|multipurpose|barrierfree/.test(sub);
    const isMale = /\bmale\b|\.men\b/.test(sub) && !/female/.test(sub);
    const isFemale = /female|women/.test(sub);
    const isMothers = c === 'nursing_room' || /mothers|nursing|baby/.test(sub);
    const hasOstomate = /ostomate|オストメイト|おすとめいと/.test(tagBag);
    const hasDiaper = isMothers || /diaper|baby|nursing|おむつ|オムツ|ベビー|べびー|授乳/.test(tagBag);
    return {
      category: 'restroom',
      kind: isMothers
        ? { ja: '授乳室・ベビーケア', en: 'Nursing room' }
        : isWheelchair
          ? { ja: 'バリアフリートイレ', en: 'Accessible restroom' }
          : KIND_LABELS.restroom,
      restroom: {
        men: isMale || (!isFemale && !isMothers),
        women: isFemale || (!isMale && !isMothers),
        accessible: isWheelchair,
        diaper: hasDiaper,
        ostomate: hasOstomate,
      },
      accessibleHint: isWheelchair,
      priority: isWheelchair ? 84 : 76,
    };
  };

  if (c === 'restroom' || c === 'nursing_room' || r.startsWith('restroom') || ic.startsWith('restroom')) {
    return restroomInfo();
  }
  if (c === 'locker' || r.includes('locker') || ic.includes('locker')) {
    return { category: 'locker', kind: KIND_LABELS.locker, priority: 74 };
  }
  if (c === 'elevator') {
    return { category: 'elevator', kind: KIND_LABELS.elevator, accessibleHint: true, priority: 86 };
  }
  if (c === 'gate') {
    return { category: 'gate', kind: KIND_LABELS.gate, priority: 90 };
  }
  if (c === 'platform' || c === 'bus' || c === 'taxi') {
    return {
      category: 'platform',
      kind: c === 'bus' ? { ja: 'バスのりば', en: 'Bus stop' } : c === 'taxi' ? { ja: 'タクシーのりば', en: 'Taxi stand' } : KIND_LABELS.platform,
      priority: 94,
    };
  }
  if (c === 'exit') {
    return { category: 'exit', kind: KIND_LABELS.exit, priority: 88 };
  }
  if (c === 'food') {
    return { category: 'food', kind: KIND_LABELS.food, priority: 66 };
  }
  if (c === 'ticketing') {
    return { category: 'info', kind: { ja: 'きっぷうりば', en: 'Ticket office' }, priority: 78 };
  }
  if (c === 'information' || c === 'atm' || c === 'first_aid' || c === 'aed' || c === 'waiting_room') {
    const kind: L10n =
      c === 'atm'
        ? { ja: 'ATM', en: 'ATM' }
        : c === 'first_aid' || c === 'aed'
          ? { ja: '救護・医療', en: 'Clinic & first aid' }
          : c === 'waiting_room'
            ? { ja: '待合室', en: 'Waiting room' }
            : KIND_LABELS.info;
    return { category: 'info', kind, priority: 72 };
  }
  if (c === 'shop' || c === 'room' || c === 'other') {
    const combined = `${name?.ja ?? ''} ${name?.en ?? ''}`;
    if (FOOD_NAME_RE.test(combined)) {
      return { category: 'food', kind: KIND_LABELS.food, priority: 66 };
    }
    return { category: 'shop', kind: KIND_LABELS.shop, priority: 62 };
  }
  return { category: 'info', kind: KIND_LABELS.info, priority: 50 };
}

/**
 * Clean-room fallback when a Japanese kana reading query (like "かいさつ") has no direct
 * synonym entry in the Rust core's category table; re-queries `search.query` by canonical category.
 */
export function kanaFallbackCategory(query: string): string | null {
  const q = query.trim().toLowerCase();
  if (!q) return null;
  if (/^(かいさつ|カイサツ|かいさつぐち|kaisatsu)/.test(q)) return 'gate';
  if (/^(えれべーた|エレベータ|erebeta)/.test(q)) return 'elevator';
  if (/^(でぐち|デグチ|deguchi|いりぐち|iriguchi)/.test(q)) return 'exit';
  if (/^(のりば|ノリバ|ほーむ|ホーム|noriba)/.test(q)) return 'platform';
  if (/^(きっぷ|キップ|kippu)/.test(q)) return 'ticketing';
  if (/^(あんない|アンナイ|annai)/.test(q)) return 'information';
  if (/^(ろっかー|ロッカー|こいんろっか)/.test(q)) return 'locker';
  return null;
}

/* ─────────────────────────── station hydration ─────────────────────────── */

/** Non-negative whole bay counts, or nothing when no bay stands. */
export function lockerBaysOf(raw: PkgPoi['locker_bays']): LockerBays | undefined {
  if (!raw) return undefined;
  const count = (n: unknown) => (typeof n === 'number' && Number.isInteger(n) && n > 0 ? n : 0);
  const bays = { small: count(raw.small), medium: count(raw.medium), large: count(raw.large) };
  return bays.small + bays.medium + bays.large > 0 ? bays : undefined;
}

export function emptyStation(): Station {
  return {
    meta: {
      id: 'loading',
      name: { ja: '読み込み中…', en: 'Loading…' },
      source: 'synthetic',
      credits: [],
    },
    floors: [],
    pois: [],
    lines: [],
    elevators: [],
    counts: { nodes: 0, edges: 0, pois: 0 },
    hasZones: false,
    quickChips: [],
    categories: [],
    levelAlias: {},
    nodeCoords: {},
    hereNodeId: 0,
    defaultLevelId: '',
  };
}

function adaptCategoryChips(raw: readonly RustCategoryChip[] | undefined): CategoryChipInfo[] {
  if (!raw) return [];
  return raw
    .filter((c) => c.count > 0)
    .map((c) => ({
      id: c.id,
      label: c.label,
      iconId: c.icon_id,
      count: c.count,
      isQuick: c.is_quick,
    }));
}

export function buildStationFromPackage(
  info: PkgInfo,
  rawPois: PkgPoi[],
  quickPicks: QuickPickItem[],
  opts: { source: 'synthetic' | 'knznav'; sizeBytes?: number; categories?: RustCategoriesResponse | null },
): Station {
  const levelById = new Map(info.levels.map((l) => [l.level_id, l]));
  const levelAlias: Record<string, LevelId> = {};

  const floors: Floor[] = info.floors
    .map((f) => {
      const canon = levelById.get(f.canonical_level_id);
      for (const member of f.level_ids) {
        levelAlias[member] = f.canonical_level_id;
      }
      levelAlias[f.canonical_level_id] = f.canonical_level_id;
      return {
        levelId: f.canonical_level_id,
        ordinal: canon?.ordinal ?? Math.round(f.z_m / 5),
        shortName: f.short_name || canon?.short_name || f.canonical_level_id,
        name: canon?.name?.ja || canon?.name?.en ? canon.name : { ja: f.short_name, en: f.short_name },
        zM: f.z_m,
      };
    })
    .sort((a, b) => a.zM - b.zM || a.ordinal - b.ordinal);

  const offRailLevels: Floor[] = info.levels
    .filter((l) => l.floor == null && levelAlias[l.level_id] === undefined)
    .map((l) => ({
      levelId: l.level_id,
      ordinal: l.ordinal,
      shortName: l.short_name || l.name?.ja || l.name?.en || l.level_id,
      name: l.name?.ja || l.name?.en ? l.name : { ja: l.short_name, en: l.short_name },
      zM: l.z_m,
    }));

  const canonLevel = (id: string): LevelId => levelAlias[id] ?? id;
  const floorZ = new Map(floors.map((f) => [f.levelId, f.zM]));

  // Build elevator assets list from package info.assets (sorted by asset_id)
  const elevatorAssets: ElevatorAsset[] = info.assets
    .filter((a) => a.connector === 'elevator' && !a.anonymous)
    .map((a) => {
      const lo = canonLevel(a.lower_level_id);
      const hi = canonLevel(a.upper_level_id);
      const zLo = floorZ.get(lo) ?? -Infinity;
      const zHi = floorZ.get(hi) ?? Infinity;
      const minZ = Math.min(zLo, zHi);
      const maxZ = Math.max(zLo, zHi);
      const serves = floors.filter((fl) => fl.zM >= minZ - 0.5 && fl.zM <= maxZ + 0.5).map((fl) => fl.levelId);
      return { assetId: a.asset_id, serves: serves.length ? serves : [lo, hi] };
    });

  const nodeCoords: Record<number, NodeCoord> = {};
  const pois: Poi[] = [];
  let assignedElevatorIdx = 0;

  for (const p of rawPois) {
    if (p.hidden) continue;
    const mapped = mapRustCategory(
      p.category,
      p.category_raw,
      p.icon_id,
      p.name,
      p.accessible,
      p.keywords,
      p.badges,
    );
    const levelId = canonLevel(p.level_id);
    const [x, y, z] = p.xyz;

    let connectorId: string | undefined;
    let serves: LevelId[] | undefined;
    if (mapped.category === 'elevator') {
      // Match asset by id hint inside poi_id, else take next available elevator asset
      const byHint = elevatorAssets.find(
        (ea) => p.poi_id.toLowerCase().includes(ea.assetId.toLowerCase()),
      );
      const chosen = byHint ?? elevatorAssets[assignedElevatorIdx++];
      if (chosen) {
        connectorId = chosen.assetId;
        serves = chosen.serves;
      }
    }

    const poi: Poi = {
      id: p.poi_id,
      category: mapped.category,
      stanaviIcon: p.stanavi_icon ?? undefined,
      kind: mapped.kind,
      // Rust resolved every language (and the provenance a Japanese second line needs) into the map.
      name: {
        ...p.name,
        ja: p.name?.ja || p.name?.en || p.poi_id,
        en: p.name?.en || p.name?.ja || p.poi_id,
      },
      levelId,
      x,
      y,
      z,
      nodeId: p.node_id,
      zone: p.fare_zone_id ? 'paid' : 'unpaid',
      restroom: mapped.restroom,
      lockerBays: lockerBaysOf(p.locker_bays),
      connectorId,
      serves,
      accessible: p.accessible || mapped.accessibleHint || undefined,
      outsideStation: mapped.category === 'exit' || undefined,
      priority: mapped.priority,
    };
    pois.push(poi);
    if (!nodeCoords[p.node_id]) {
      nodeCoords[p.node_id] = { id: p.node_id, x, y, z, levelId };
    }
  }

  // Pick a sensible default "you are here" node (prefer entrance / quick_pick on ground floor)
  const groundFloor =
    floors.find((f) => f.ordinal === 0) ??
    floors.find((f) => /^1F$/i.test(f.shortName)) ??
    floors[0];
  const defaultLevelId = groundFloor?.levelId ?? '';

  const entrancePoi =
    pois.find((p) => p.category === 'exit' && p.levelId === defaultLevelId) ??
    pois.find((p) => p.category === 'gate' && p.levelId === defaultLevelId) ??
    pois.find((p) => p.levelId === defaultLevelId) ??
    pois[0];

  let hereNodeId = entrancePoi?.nodeId ?? 0;
  if (!entrancePoi && quickPicks.length > 0) {
    hereNodeId = quickPicks[0].node_id;
  }
  if (!nodeCoords[hereNodeId] && quickPicks.length > 0) {
    const qp = quickPicks.find((q) => q.node_id === hereNodeId) ?? quickPicks[0];
    const lvl = canonLevel(qp.level_id);
    nodeCoords[qp.node_id] = { id: qp.node_id, x: 0, y: 0, z: floorZ.get(lvl) ?? 0, levelId: lvl };
  }

  const hereLevel = nodeCoords[hereNodeId]?.levelId ?? defaultLevelId;

  return {
    meta: {
      id: info.station_id,
      name: {
        ...info.name,
        ja: info.name?.ja || info.name?.en || info.station_id,
        en: info.name?.en || info.name?.ja || info.station_id,
      },
      source: opts.source,
      credits: ['Kanizu Navigation Core (Rust/Wasm)'],
      schemaVersion: info.schema_version,
      generation: info.generation,
      generatedAt: info.generated_at,
      sizeBytes: opts.sizeBytes,
    },
    floors,
    offRailLevels,
    pois,
    lines: [],
    elevators: elevatorAssets,
    counts: info.counts,
    hasZones: opts.categories?.has_zones ?? info.fare_zones.length > 1,
    quickChips: adaptCategoryChips(opts.categories?.chips),
    categories: adaptCategoryChips(opts.categories?.categories),
    levelAlias,
    nodeCoords,
    hereNodeId,
    defaultLevelId: hereLevel || defaultLevelId,
  };
}

/* ─────────────────────────── route adaptation ─────────────────────────── */

function mapManeuver(m: RustStep['maneuver']): { kind: StepKind; turn?: Turn } {
  switch (m) {
    case 'start':
      return { kind: 'start' };
    case 'arrive':
      return { kind: 'arrive' };
    case 'pass_ticket_gate':
      return { kind: 'gate' };
    case 'take_elevator':
      return { kind: 'elevator' };
    case 'take_escalator':
      return { kind: 'escalator' };
    case 'take_stairs':
      return { kind: 'stairs' };
    case 'take_ramp':
      return { kind: 'ramp' };
    case 'take_moving_walkway':
      return { kind: 'moving_walkway' };
    case 'turn_left':
    case 'slight_left':
      return { kind: 'walk', turn: 'left' };
    case 'turn_right':
    case 'slight_right':
      return { kind: 'walk', turn: 'right' };
    case 'u_turn':
      return { kind: 'walk', turn: 'back' };
    case 'continue':
    default:
      return { kind: 'walk', turn: 'straight' };
  }
}

export function adaptRustGuidance(
  g: import('./types.ts').RustGuidedRoute | undefined,
  levelIdsByIndex: readonly string[],
  levelAlias: Record<string, LevelId>,
  metrics?: { distanceM: number; durationS: number; edgeIds?: number[] },
): GuidedRoute | null {
  if (!g || g.points.length === 0) return null;
  const canon = (id: string) => levelAlias[id] ?? id;

  const points: RoutePoint[] = g.points.map((pt) => ({
    x: pt.xyz[0],
    y: pt.xyz[1],
    z: pt.xyz[2],
    levelId: canon(levelIdsByIndex[pt.level] ?? ''),
    hop: pt.hop,
  }));

  const steps: RouteStep[] = g.steps.map((st) => {
    const { kind, turn } = mapManeuver(st.maneuver);
    return {
      kind,
      levelId: canon(st.level_id),
      toLevelId: st.floor_change ? canon(st.floor_change.to_level_id) : undefined,
      title: st.instruction,
      detail: st.detail ?? undefined,
      distanceM: st.distance_m,
      cumulativeM: st.cumulative_m,
      seconds: st.duration_s,
      ptRange: [st.point_range[0], st.point_range[1]],
      fromNodeId: st.from_node_id,
      connectorId: st.asset_id ?? undefined,
      icOnly: st.ic_only || undefined,
      direction: st.floor_change?.direction,
      gateDirection: st.gate_direction ?? undefined,
      turn,
      outdoor: st.outdoor || undefined,
      landmarkPoiId: st.landmark_poi_id ?? undefined,
    };
  });

  const levels: LevelId[] = [];
  for (const rawLvl of g.summary.level_ids) {
    const lvl = canon(rawLvl);
    if (levels[levels.length - 1] !== lvl) levels.push(lvl);
  }

  const connectors = g.summary.connectors
    .filter((c): c is typeof c & { kind: ConnectorKind } => c.kind !== 'other')
    .map((c) => ({
      kind: c.kind,
      connectorId: c.asset_id ?? undefined,
      from: canon(c.from_level_id),
      to: canon(c.to_level_id),
    }));

  const distanceM = metrics?.distanceM ?? g.summary.distance_m;
  const durationS = metrics?.durationS ?? g.summary.duration_s;

  return {
    path: {
      costM: durationS * WALK_SPEED_MPS,
      lengthM: distanceM,
      seconds: durationS,
      edgeIds: metrics?.edgeIds ?? [],
    },
    points,
    steps,
    summary: {
      levels,
      connectors,
      gates: g.summary.gates,
      outdoorM: g.summary.outdoor_m,
      stepFree: g.summary.step_free,
    },
    cumulative: g.cumulative_m,
  };
}

export function adaptRustRoute(
  res: RustRouteSuccess,
  levelIdsByIndex: readonly string[],
  levelAlias: Record<string, LevelId>,
): GuidedRoute | null {
  return adaptRustGuidance(res.guidance, levelIdsByIndex, levelAlias, {
    distanceM: res.distance_m,
    durationS: res.duration_s,
    edgeIds: res.hops.map((h) => h.edge),
  });
}

/* ─────────────────────────── search adaptation ─────────────────────────── */

export interface AdaptedSearchHit {
  poi: Poi;
  range?: [number, number];
  distance: number | null;
}

export function adaptSearchHits(
  hits: RustSearchHit[],
  poiById: ReadonlyMap<string, Poi>,
): AdaptedSearchHit[] {
  const out: AdaptedSearchHit[] = [];
  for (const hit of hits) {
    const poi = poiById.get(hit.poi_id);
    if (!poi) continue;
    out.push({
      poi,
      range: hit.match_range_utf16 ? [hit.match_range_utf16[0], hit.match_range_utf16[1]] : undefined,
      distance: hit.distance,
    });
  }
  return out;
}
