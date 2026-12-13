import type { L10n, Lang } from '../domain/types.ts';

export interface PkgLevelInfo {
  level_id: string;
  short_name: string;
  name: L10n;
  ordinal: number;
  z_m: number;
  /** `null` for a graph-only level (absent from `manifest.floors`), which has no storey. */
  floor: number | null;
  in_manifest: boolean;
}

export interface PkgFloorInfo {
  short_name: string;
  z_m: number;
  canonical_level_id: string;
  level_ids: string[];
  glb: { path: string; file_offset?: number; len?: number; aligned?: boolean; error?: string } | null;
}

export interface PkgAssetInfo {
  asset_id: string;
  connector: string | null;
  fare_gate: boolean;
  lower_level_id: string;
  upper_level_id: string;
  authored: boolean;
  anonymous: boolean;
}

export interface PkgInfo {
  generation: number;
  schema_version: string;
  station_id: string;
  name: L10n;
  generated_at: string;
  content_hash: string | null;
  levels: PkgLevelInfo[];
  floors: PkgFloorInfo[];
  assets: PkgAssetInfo[];
  fare_zones: string[];
  counts: { nodes: number; edges: number; pois: number };
  warnings: string[];
}

export interface PkgPoi {
  poi_id: string;
  name: L10n;
  category: string;
  category_raw: string;
  level_id: string;
  node_id: number;
  xyz: [number, number, number];
  lon_lat: [number, number];
  icon_id: string | null;
  stanavi_icon?: string;
  fare_zone_id: string | null;
  accessible: boolean;
  step_free_reachable: boolean;
  hidden: boolean;
  /** Schema 1.4: the shorter form the name states, resolved for every language. */
  short_name?: L10n | null;
  category_name?: L10n | null;
  asset_id?: string | null;
  is_machine?: boolean;
  /** Coin-locker bays by size from `3d/instances.json`; null when none stand in the POI's unit. */
  locker_bays?: { small: number; medium: number; large: number } | null;
  /** Optional explicit search keywords (present on `poi.get` or package payloads). */
  keywords?: string[];
  /** Optional explicit service/amenity badges attached to a POI. */
  badges?: string[];
  /** Names resolved by Rust for the call's `lang` (search calls that pass one, `poi.get`). */
  display?: RustPoiDisplay;
}

/** A localized text resolved by Rust for one UI language, with its Japanese physical-signage second line. */
export interface RustText {
  text: string;
  secondary_ja: string | null;
  is_machine: boolean;
}

export interface RustPoiDisplay {
  lang: import('../domain/types.ts').Lang;
  name: string;
  secondary_ja: string | null;
  /** Machine-translated: for the About disclosure, never a map badge. */
  is_machine: boolean;
  is_generic: boolean;
  reading: string | null;
  short_name: string | null;
  category_name: string | null;
  level: RustText;
  building: RustText | null;
}

/** `station.info`. */
export interface RustStationInfo {
  fence: RustFence;
  lang: import('../domain/types.ts').Lang;
  station_id: string;
  name: RustText;
  levels: { level_id: string; short_name: string; building_id: string | null; name: RustText }[];
  buildings: { building_id: string; name: RustText }[];
}

export interface QuickPickItem {
  kind: string;
  poi_id: string | null;
  node_id: number;
  level_id: string;
  label_ja?: string;
  label_en?: string;
  name?: L10n;
}

export interface RustFence {
  package_generation: number;
  overlay_revision: number;
}

export interface RustRouteHop {
  edge: number;
  reversed: boolean;
  from: number;
  to: number;
  duration_s: number;
}

export interface RustFloorChange {
  from_level_id: string;
  to_level_id: string;
  from_short_name: string;
  to_short_name: string;
  direction: 'up' | 'down';
}

export interface RustStep {
  maneuver:
    | 'start'
    | 'continue'
    | 'turn_left'
    | 'turn_right'
    | 'slight_left'
    | 'slight_right'
    | 'u_turn'
    | 'take_elevator'
    | 'take_escalator'
    | 'take_stairs'
    | 'take_ramp'
    | 'take_moving_walkway'
    | 'pass_ticket_gate'
    | 'arrive';
  level_id: string;
  floor_change: RustFloorChange | null;
  instruction: L10n;
  detail: L10n | null;
  distance_m: number;
  duration_s: number;
  cumulative_m: number;
  point_range: [number, number];
  from_node: number;
  from_node_id: number;
  asset_id: string | null;
  step_free: boolean;
  outdoor: boolean;
  ic_only: boolean;
  gate_direction: 'enter' | 'exit' | 'transfer' | null;
  turn_deg: number | null;
  landmark_poi_id?: string | null;
}

export interface RustRoutePoint {
  xyz: [number, number, number];
  lon_lat: [number, number];
  level: number;
  hop: number;
}

export interface RustConnectorUse {
  kind: 'stairs' | 'escalator' | 'elevator' | 'ramp' | 'moving_walkway' | 'other';
  asset_id: string | null;
  from_level_id: string;
  to_level_id: string;
}

export interface RustGuidanceSummary {
  distance_m: number;
  duration_s: number;
  level_ids: string[];
  connectors: RustConnectorUse[];
  gates: number;
  outdoor_m: number;
  step_free: boolean;
}

export interface RustStepChunk {
  start_step: number;
  end_step: number;
  level_id: string;
}

export interface RustGuidedRoute {
  fence: RustFence;
  points: RustRoutePoint[];
  cumulative_m: number[];
  steps: RustStep[];
  summary: RustGuidanceSummary;
  destination: number;
  chunks?: RustStepChunk[];
}

export interface RustStaffPoi {
  poi_id: string;
  name: L10n;
  category: string;
  level_id: string;
  node_id: number;
  reachable_step_free: boolean;
  eta_s: number | null;
  /** Route refusals only; `search.nearest` groups leave it out. */
  straight_line_m?: number;
}

export type RustProfile = 'shortest' | 'fastest' | 'assisted' | 'step_free';

export interface RustRouteSuccess {
  outcome: 'route';
  fence: RustFence;
  profile: RustProfile;
  stale_overlay_warning: boolean;
  origin: number;
  destination: number;
  origin_node_id: number;
  destination_node_id: number;
  distance_m: number;
  duration_s: number;
  outdoor_m: number;
  step_free: boolean;
  width_unverified: boolean;
  hops: RustRouteHop[];
  guidance?: RustGuidedRoute;
}

export interface RustStepFreeBlocked {
  outcome: 'step_free_blocked_by_outage';
  fence: RustFence;
  origin_node_id: number;
  destination_node_id: number;
  blocking_asset_ids: string[];
  staff_assistance_pois: RustStaffPoi[];
  non_step_free_alternative_available: boolean;
}

export interface RustNoRoute {
  outcome: 'no_route';
  fence: RustFence;
  origin_node_id: number;
  destination_node_id: number;
  reason: string;
  blocking_asset_ids: string[];
}

export type RustRouteOutcome = RustRouteSuccess | RustStepFreeBlocked | RustNoRoute;

export type RustZoneRelation = 'same_zone' | 'via_gate' | 'unreachable';

export interface RustSearchHit extends PkgPoi {
  score: number;
  match_range_utf16: [number, number] | null;
  distance: number | null;
  /** Present when the query carried `rank_by_walking`: real seconds / metres, never `prefer_indoor`-weighted. */
  walk_s?: number | null;
  walk_m?: number | null;
  zone_relation?: RustZoneRelation;
  gate_crossings?: number | null;
  via_gate?: { asset_id: string | null; name: L10n | null } | null;
  out_of_service?: boolean;
}

/** Counterfactual for an empty result (ADR-05: never relaxes step-free or accessible filters). */
export interface RustEmptyRecovery {
  other_zone?: { paid: 'paid' | 'free'; count: number; nearest_walk_s: number | null };
  other_floors?: { count: number; level_id: string; nearest_walk_s: number | null };
  suggested_chips: string[];
}

export interface RustSearchResponse {
  fence: RustFence;
  hits: RustSearchHit[];
  recovery?: RustEmptyRecovery;
}

export interface RustNearestGroup {
  id: string;
  hero: RustSearchHit | null;
  hits: RustSearchHit[];
  count: number;
  same_zone_count: number;
  via_gate_count: number;
  step_free_blocked_by_outage: boolean;
  staff_assistance_pois: RustStaffPoi[];
  recovery?: RustEmptyRecovery;
}

export interface RustNearestResponse {
  fence: RustFence;
  position_known: boolean;
  groups: RustNearestGroup[];
}

export interface RustCategoryChip {
  id: string;
  label: L10n;
  icon_id: string;
  count: number;
  is_quick: boolean;
}

export interface RustCategoriesResponse {
  fence: RustFence;
  has_zones: boolean;
  chips: RustCategoryChip[];
  categories: RustCategoryChip[];
}

export interface RustMarkerInput {
  id: number;
  class: 'designated_point' | 'transition_next' | 'transition_back' | 'result_pin' | 'saved_spot';
  level_id: string;
  east_m: number;
  north_m: number;
}

export interface RustPositionEstimate {
  seq: number;
  tier: 'manual' | 'anchor' | 'sensor' | 'radio';
  xyz: [number, number, number];
  level_id: string;
  node_id: number | null;
  floor_locked: boolean;
  floor_confidence?: number;
  accuracy_m: number;
  heading_deg: number | null;
  fence: RustFence;
  relocated?: boolean;
  suggested_level_id?: string;
  zone_ambiguous?: boolean;
  floor_short_name?: string;
}

export interface RustRouteProgress {
  state: 'on_route' | 'drifting' | 'off_route' | 'arrived';
  matched_xyz: [number, number, number];
  distance_from_route_m: number | null;
  progress_m: number;
  remaining_m: number;
  remaining_s: number;
  step_index: number;
  wrong_floor: boolean;
  reroute_recommended: boolean;
  route_is_current: boolean;
}

export interface RustAnchorResult {
  anchor_id?: string | null;
  matched: string;
  node_id?: number | null;
  level_id: string;
  facing_deg?: number | null;
  to?: string | null;
}

export interface RustPositionResponse extends RustRouteSyncReply {
  estimate: RustPositionEstimate | null;
  route_progress?: RustRouteProgress;
  nav?: RustNavState;
  anchor?: RustAnchorResult;
  to?: string | null;
}

export interface RustLegTransitionAnchor {
  east_m: number;
  north_m: number;
  to_level_id: string;
  to_floor_index?: number | null;
  connector?: string | null;
}

export interface RustRouteFloor {
  leg_index: number;
  level_id: string;
  floor_index?: number | null;
  short_name?: string | null;
  next_anchor?: RustLegTransitionAnchor | null;
  prev_anchor?: RustLegTransitionAnchor | null;
}

/* ─────────────────────────── Active Navigation (`nav.*`) ─────────────────────────── */

export type RustNavMode = 'live' | 'step_through' | 'demo';
export type RustNavConfidence = 'none' | 'poor' | 'fair' | 'high';
export type RustManeuverStage = 'cruise' | 'prepare' | 'imminent';
export type RustRideStage = 'approach' | 'board' | 'waiting' | 'riding' | 'wrong_stop' | 'alight' | 'orient';
export type RustNavTone = 'route' | 'attention' | 'success';
export type RustVoiceMode = 'mute' | 'alerts' | 'full';
export type RustDoorSide = 'front' | 'rear' | 'left' | 'right';
export type RustConnectorKind = 'stairs' | 'escalator' | 'elevator' | 'ramp' | 'moving_walkway' | 'other';

export type RustNavGlyph =
  | 'start'
  | 'continue'
  | 'turn_left'
  | 'turn_right'
  | 'slight_left'
  | 'slight_right'
  | 'u_turn'
  | 'elevator_up'
  | 'elevator_down'
  | 'escalator_up'
  | 'escalator_down'
  | 'stairs_up'
  | 'stairs_down'
  | 'ramp_up'
  | 'ramp_down'
  | 'moving_walkway'
  | 'gate'
  | 'arrive'
  | 'warning';

export interface RustLevelRef {
  level_id: string;
  short_name: string;
}

export interface RustRerouteOffer {
  delta_s: number;
  delta_m: number;
  new_duration_s: number;
  new_distance_m: number;
  fare_gate_change: boolean;
}

export type RustTripPhase =
  | { kind: 'guiding'; maneuver: number; stage: RustManeuverStage }
  | { kind: 'transition'; transition: number; stage: RustRideStage }
  | { kind: 'off_route'; offer: RustRerouteOffer | null }
  | { kind: 'wrong_floor'; observed: RustLevelRef; expected: RustLevelRef }
  | { kind: 'arriving' }
  | { kind: 'arrived' }
  | { kind: 'paused'; resume: 'manual_or_auto' | 'manual_only' }
  /** ADR-05: no route to the destination is left; the core withdrew the guidance until one replaces it. */
  | { kind: 'blocked'; step_free: boolean }
  | { kind: 'ended' };

export interface RustBannerText {
  text: string;
  lang: string;
}

export interface RustLookahead {
  glyph: RustNavGlyph;
  text: RustBannerText;
}

export interface RustNavBanner {
  glyph: RustNavGlyph;
  chained?: RustNavGlyph;
  countdown_m?: number;
  approximate: boolean;
  primary: RustBannerText;
  lookahead?: RustLookahead;
  tone: RustNavTone;
  anchors: [string | null, string | null];
  anchor_ja?: string;
}

export interface RustStripSegment {
  level_id: string;
  short_name: string;
  share: number;
  connector?: RustConnectorKind;
}

export interface RustNavHud {
  remaining_m: number;
  remaining_s: number;
  progress: number;
  floor_changes_left: number;
  strip: RustStripSegment[];
  strip_at: number;
}

export interface RustDoorHint {
  entry?: RustDoorSide | null;
  exit?: RustDoorSide | null;
}

export interface RustEscalatorBank {
  index: number;
  count: number;
}

export interface RustTransitionState {
  transition_index: number;
  asset_id?: string;
  kind: RustConnectorKind;
  direction: 'up' | 'down';
  from: RustLevelRef;
  to: RustLevelRef;
  stage: RustRideStage;
  ride_fraction: number;
  flight_count: number;
  observed_stop?: RustLevelRef;
  exit_turn_deg?: number;
  door?: RustDoorHint;
  stops: string[];
  bank?: RustEscalatorBank;
  stand_side?: 'left' | 'right';
}

export type RustNavPrompt =
  | ({ kind: 'reroute_offer' } & RustRerouteOffer)
  | { kind: 'wrong_floor'; observed: RustLevelRef; expected: RustLevelRef }
  | { kind: 'fix_position' }
  | { kind: 'confirm_arrival' }
  | { kind: 'elevator_wait_alternative'; waited_s: number }
  | { kind: 'step_free_blocked' }
  | { kind: 'no_route' };

export interface RustNavArrival {
  arrived: boolean;
  level: RustLevelRef;
  distance_m: number;
  floor_changes: number;
  side?: string;
}

export interface RustNavCue {
  cue_seq: number;
  kind: string;
  step_index?: number;
  haptic?:
    | 'tick'
    | 'double'
    | 'warning'
    | 'success'
    | 'step_free_blocked'
    | 'turn_left'
    | 'turn_right'
    | 'off_route'
    | 'wrong_floor'
    | 'arrival';
  spoken?: RustBannerText;
  voice_level: 'alerts' | 'full';
  expires_at_m?: number;
  timestamp_ms: number;
}

export interface RustNavState {
  seq: number;
  fence: RustFence;
  mode: RustNavMode;
  phase: RustTripPhase;
  confidence: RustNavConfidence;
  banner: RustNavBanner;
  hud: RustNavHud;
  transition?: RustTransitionState;
  prompt?: RustNavPrompt;
  arrival?: RustNavArrival;
  cues: RustNavCue[];
  undo_end_until_ms?: number;
  step_index: number;
  step_count: number;
  progress_m: number;
  locale: Lang;
  voice: RustVoiceMode;
}

/**
 * The route-sync fields of a reply. `route_revision` counts every replacement or withdrawal of the
 * active guidance. A reply that replaced the route carries the new `guidance`; one that withdrew it
 * from a trip that goes on (blocked) carries `"guidance": null`.
 */
export interface RustRouteSyncReply {
  nav?: RustNavState | null;
  guidance?: RustGuidedRoute | null;
  route_revision?: number;
}

export interface RustNavResponse extends RustRouteSyncReply {
  nav: RustNavState | null;
  outcome?: 'route' | 'step_free_blocked_by_outage' | 'no_route';
  /** Why no route was found: with `outcome` other than `"route"`, or null when no origin could be placed. */
  refusal?: Omit<RustStepFreeBlocked, 'outcome'> | Omit<RustNoRoute, 'outcome'> | null;
}

/** `nav.guidance`: the active guidance, or null when there is none (a blocked trip). */
export interface RustNavGuidanceResponse {
  guidance: RustGuidedRoute | null;
  route_revision: number;
}

export interface RustLabelCatalogEntry {
  label_id: number;
  kind: 'poi' | 'floor' | 'building';
  floor: number;
  tier: number;
  poi_id?: string;
  level_id?: string;
  name?: L10n;
  category?: string;
  icon_id?: string | null;
  stanavi_icon?: string;
  accessible?: boolean;
  /** `kind: "building"`: what it names, its logo's package path, and its roof height. */
  building_kind?: 'building' | 'station';
  logo?: string | null;
  height_m?: number | null;
}

export interface RustPickHit {
  floor: number;
  level_id: string;
  unit_id: string | null;
  poi_id: string | null;
  enu: [number, number, number];
}

export interface RustMapView {
  active_floor: number;
  level_id: string | null;
  mode: 'plan_2d' | 'oblique_3d';
  cutaway: 'single_floor' | 'cutaway' | 'ghost' | 'route_stack';
  cutaway_mode: 'single_floor' | 'stack' | 'stack_ghost' | 'route_stack';
  /** The spread drawn; `explode_requested` is the one asked for, `explode_max` the widest the view allows. */
  explode: number;
  explode_requested: number;
  explode_max: number;
  reduced_motion: boolean;
  theme: 'light' | 'dark';
  azimuth_rad: number;
  tilt_rad: number;
  span_m: number;
}

export interface LocationInput {
  node_id?: number;
  poi_id?: string;
  x?: number;
  y?: number;
  level_id?: string;
  exact_level?: boolean;
  max_distance_m?: number;
}

/** Position flags matching `KnzPositionAnchor` in `crates/knz-ffi/src/map/records.rs`. */
export const POS_PRESENT = 1 << 0;
export const POS_FLOOR_SHOWN = 1 << 1;
export const POS_HAS_HEADING = 1 << 2;
export const POS_FLOOR_LOCKED = 1 << 3;
export const POS_ON_SCREEN = 1 << 4;
export const POS_STALE = 1 << 5;

/**
 * Label flags and bit masks matching `KnzLabelAnchor` in `crates/knz-ffi/src/map/records.rs`.
 *
 * Note: `DEGRADE` and `SIDE` hold **post-shift** values (`(flags & LABEL_DEGRADE_MASK) >> LABEL_DEGRADE_SHIFT`,
 * `(tier & LABEL_SIDE_MASK) >> LABEL_SIDE_SHIFT`), unlike the pre-shifted C macros `KNZ_LABEL_DEGRADE_*` /
 * `KNZ_LABEL_SIDE_*` in `knz_ffi.h`. Always mask `tier` with `LABEL_TIER_MASK` (`0x3F`) before reading tier or
 * marker class.
 */
export const LABEL_SELECTED = 1 << 0;
export const LABEL_FLOOR_TAG = 1 << 1;
export const LABEL_MARKER = 1 << 2;
export const LABEL_DEGRADE_MASK = 0x18;
export const LABEL_DEGRADE_SHIFT = 3;
export const DEGRADE = { FULL: 0, NAME: 1, ICON: 2, DOT: 3 } as const;
export type LabelDegrade = (typeof DEGRADE)[keyof typeof DEGRADE];
export const LABEL_LEAVING = 1 << 5;
export const LABEL_ROUTE_FLOOR = 1 << 6;
export const LABEL_TIER_MASK = 0x3f;
export const LABEL_SIDE_MASK = 0xc0;
export const LABEL_SIDE_SHIFT = 6;
export const SIDE = { RIGHT: 0, LEFT: 1, TOP: 2, BOTTOM: 3 } as const;
export type LabelSide = (typeof SIDE)[keyof typeof SIDE];

/** Cutaway PiP flags matching `KNZ_PIP_*` in `crates/knz-ffi/include/knz_ffi.h` (ABI 5). */
export const PIP_ACTIVE = 1 << 0;
export const PIP_READY = 1 << 1;
export const PIP_ELEVATOR = 1 << 2;
export const PIP_CACHED_HIT = 1 << 3;
export const PIP_NONE = 0xffffffff;

/** One served or pass-through storey in a `map.set_pip` reply (`crates/knz-ffi/src/map.rs`). */
export interface RustPipStop {
  level_id: string;
  short_name: string;
  /** IMDF ordinal of the storey. */
  ordinal: number;
  is_stop: boolean;
  door_bearing_deg: number | null;
}

export interface RustPipResponse {
  active: boolean;
  ready: boolean;
  kind?: string | null;
  transition_index?: number | null;
  from_level?: string | null;
  to_level?: string | null;
  stops?: RustPipStop[];
  board_door_deg?: number | null;
  exit_door_deg?: number | null;
}

export interface RustPipParams {
  enabled: boolean;
  rect_pt?: [number, number, number, number];
  corner_radius_pt?: number;
  expanded?: boolean;
  transition_index?: number;
}

/** Default 3D azimuth in `knz_scene::camera::AZIMUTH_3D`. */
export const REST_AZIMUTH_3D = -0.42;

export type ViewMode = '2d' | '3d';
