/**
 * In-memory station view-model hydrated from the Rust wasm core (`KnzPackage`).
 *
 * All routing, search, guidance, and 3D rendering run in Rust (`KnzSession` + `KnzMap`).
 * Everything spatial here is in the package's local ENU metric frame (metres).
 */

/** UI chrome language (Japanese or English) until the five-language string table lands. */
export type Locale = 'ja' | 'en';
/** BCP-47 UI language: package names resolve in all five. */
export type Lang = 'ja' | 'en' | 'zh-Hant' | 'zh-Hans' | 'ko';
/**
 * A localized string. Package text from the Rust core carries every `Lang` already resolved,
 * the `ja-Hira` reading, and `_generic` / `_fallback` when `ja` is not the sign's text.
 */
export type L10n = {
  ja: string;
  en: string;
  'zh-Hant'?: string;
  'zh-Hans'?: string;
  ko?: string;
  'ja-Hira'?: string;
  _generic?: boolean;
  _fallback?: string[];
};

export type LevelId = string;
export type PoiId = string;

export interface Floor {
  levelId: LevelId;
  ordinal: number;
  shortName: string;
  name: L10n;
  zM: number;
}

export type ConnectorKind = 'stairs' | 'escalator' | 'elevator' | 'ramp' | 'moving_walkway';

export type CategoryId =
  | 'restroom'
  | 'locker'
  | 'elevator'
  | 'gate'
  | 'food'
  | 'shop'
  | 'platform'
  | 'exit'
  | 'info';

export type FareZone = 'paid' | 'unpaid';

/** Coin-locker size classes; `LW` is the large-wide bay and `XL` is extra-large for suitcases and strollers. */
export type LockerSize = 'SS' | 'S' | 'M' | 'L' | 'LW' | 'XL';
export interface LockerRow {
  size: LockerSize;
  priceYen: number;
  free: number | null; // null = live count unknown
  total: number;
  dimsCm: string;
}

/** Coin-locker bays by size, counted from the package's `3d/instances.json`: bays, not compartments, prices or availability. */
export interface LockerBays {
  small: number;
  medium: number;
  large: number;
}

export interface LockerInfo {
  rows: LockerRow[];
  reservable: boolean;
  payment: L10n;
  /** Optional structured operator-neutral payment tags (e.g. 'Transit IC', 'Cashless', 'Cash'). */
  paymentMethods?: string[];
}

/** What a restroom block offers. The detail card shows all five, present or not. */
export interface RestroomAmenities {
  men: boolean;
  women: boolean;
  /** Barrier-free (wheelchair-accessible) stall. */
  accessible: boolean;
  diaper: boolean;
  ostomate: boolean;
}

/** A staffed luggage counter (cloak): priced per item, open only while staffed. */
export interface LuggageCounter {
  priceYen: number;
  unit: L10n;
  note?: L10n;
}

/** 0 = quiet · 1 = a little busy · 2 = full. Three states, never a percentage. */
export type CrowdLevel = 0 | 1 | 2;

export interface Hours {
  open: string; // "07:00"
  close: string; // "22:30" (may be past midnight, e.g. "25:00")
  note?: L10n;
  allDay?: boolean; // first to last train
}

export interface Poi {
  id: PoiId;
  category: CategoryId;
  /** Canonical Sta.Navi icon ID from the Rust core (e.g. `poi_default_toilet`). */
  stanaviIcon?: string;
  /** Finer label shown under the name ("Cafe", "Bento", "Accessible restroom"). */
  kind: L10n;
  name: L10n;
  levelId: LevelId;
  x: number;
  y: number;
  z: number;
  nodeId: number;
  unitId?: string;
  zone: FareZone;
  hours?: Hours;
  crowd?: CrowdLevel;
  seats?: number;
  tags?: L10n[];
  description?: L10n;
  /** Package fact: bays by size. */
  lockerBays?: LockerBays;
  /** Simulated availability: dev builds only, always under a "Demo data" badge. */
  locker?: LockerInfo;
  restroom?: RestroomAmenities;
  counter?: LuggageCounter;
  lineId?: string;
  /** For elevator POIs: the physical connector they stand for and the floors served. */
  connectorId?: string;
  serves?: LevelId[];
  accessible?: boolean;
  icOnly?: boolean;
  /** True for exits and station-front annex POIs that also hand off to external street maps. */
  outsideStation?: boolean;
  /** Higher = survives marker decluttering longer. */
  priority: number;
}

export interface Line {
  id: string;
  name: L10n;
  color: string;
  symbol: string;
}

export interface ElevatorAsset {
  assetId: string;
  serves: LevelId[];
}

export interface NodeCoord {
  id: number;
  x: number;
  y: number;
  z: number;
  levelId: LevelId;
}

export interface StationMeta {
  id: string;
  name: L10n;
  source: 'synthetic' | 'knznav';
  credits: string[];
  schemaVersion?: string;
  generation?: number;
  generatedAt?: string;
  sizeBytes?: number;
}

export interface CategoryChipInfo {
  id: string;
  label: L10n;
  iconId: string;
  count: number;
  isQuick: boolean;
}

export interface Station {
  meta: StationMeta;
  floors: Floor[]; // sorted by zM / ordinal ascending (one per distinct storey)
  /** Levels the routing graph reaches that have no storey on the floor rail; looked up only for names. */
  offRailLevels?: Floor[];
  pois: Poi[];
  lines: Line[];
  elevators: ElevatorAsset[];
  counts: { nodes: number; edges: number; pois: number };
  /** True when the active package has paid/free fare zones (`search.categories`). */
  hasZones: boolean;
  /** Data-driven quick-chips with `count > 0` from `search.categories`. */
  quickChips: CategoryChipInfo[];
  /** Full category list with `count > 0` from `search.categories`. */
  categories: CategoryChipInfo[];
  /** Maps any raw package level_id (e.g. an annex sharing a floor mesh) to its canonical floor levelId. */
  levelAlias: Record<string, LevelId>;
  /** Known node coordinates (POIs, quick-picks, entrance) for camera targeting. */
  nodeCoords: Record<number, NodeCoord>;
  /** Node the simulated "you are here" dot starts on. */
  hereNodeId: number;
  defaultLevelId: LevelId;
}

export type RouteProfile = 'fastest' | 'stepfree' | 'indoor';

export const WALK_SPEED_MPS = 1.25;
