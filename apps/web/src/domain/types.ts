/**
 * In-memory station model shared by the synthetic fixture and the `.knznav` loader.
 *
 * Everything spatial is in the package's local ENU metric frame:
 *   x = east (m), y = north (m), z = up (m, relative to the manifest anchor).
 * The WGS84 → ECEF → ENU conversion happens once, at load time (lib/geo.ts).
 */

export type Locale = 'ja' | 'en';
export type L10n = { ja: string; en: string };

export type LevelId = string;
export type PoiId = string; // IMDF amenity/unit UUID — the single identity across 2D, 3D, search and routing

export interface Floor {
  levelId: LevelId;
  ordinal: number;
  shortName: string;
  name: L10n;
  zM: number;
}

export type NodeKind = 'walk' | 'landing' | 'gate' | 'elevator' | 'entrance' | 'platform';
export type ConnectorKind = 'stairs' | 'escalator' | 'elevator' | 'ramp' | 'moving_walkway';

export interface NavNode {
  id: number;
  x: number;
  y: number;
  z: number;
  levelId: LevelId;
  kind: NodeKind;
  unitId?: string;
}

export interface NavEdge {
  id: number;
  from: number;
  to: number;
  costM: number;
  stepFree: boolean;
  oneWay: boolean;
  fareGate: boolean;
  paidZone?: boolean;
  connector: ConnectorKind | null;
  /** Clear walking width, when the package records one. Step-free routing needs 0.8 m. */
  widthM?: number;
  /** Intermediate [x, y, z] ENU waypoints (stair landings, shaft travel). */
  via?: [number, number, number][];
  /** Additive v1.x fields — readers ignore them when absent. */
  outdoor?: boolean;
  /** Stable id of the physical connector, e.g. `EV-A`. Outages are keyed on this. */
  connectorId?: string;
  /** Display name of a named gate / connector. */
  name?: L10n;
  icOnly?: boolean;
  uturn?: boolean;
}

export interface NavGraph {
  nodes: NavNode[];
  edges: NavEdge[];
}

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
  /** Finer label shown under the name ("Cafe", "Bento", "Multipurpose restroom"). */
  kind: L10n;
  name: L10n;
  /** Hiragana reading + romaji / synonyms used by search only. */
  search?: string[];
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

/**
 * A fixed mark on a platform edge that is always worth showing, independent of search
 * or category — today only the door position where a wheelchair user can board unaided.
 */
export interface EdgeMarker {
  id: string;
  kind: 'wheelchair-door';
  levelId: LevelId;
  x: number;
  y: number;
  z: number;
  name: L10n;
  lineId?: string;
}

export interface Line {
  id: string;
  name: L10n;
  color: string;
  symbol: string;
}

export interface StationMeta {
  id: string;
  name: L10n;
  source: 'synthetic' | 'knznav';
  credits: string[];
  generatedAt?: string;
  sizeBytes?: number;
}

export interface Station {
  meta: StationMeta;
  floors: Floor[]; // sorted by ordinal ascending
  graph: NavGraph;
  pois: Poi[];
  lines: Line[];
  edgeMarkers?: EdgeMarker[];
  /** Node the simulated "you are here" dot starts on. */
  hereNodeId: number;
  defaultLevelId: LevelId;
}

export type RouteProfile = 'fastest' | 'stepfree' | 'indoor';

export const WALK_SPEED_MPS = 1.25;
