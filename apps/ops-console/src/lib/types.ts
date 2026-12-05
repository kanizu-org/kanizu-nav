/**
 * The nav-gateway admin API, as JSON. Field names are the gateway's own
 * (`crates/nav-gateway/src/{model,gateway,alignment}.rs`); nothing here is
 * the upstream `v0200` wire format, which never leaves the gateway.
 */

/** `GET /api/session`: how this console reaches a gateway, if it does. */
export type ConsoleConnection =
  | { mode: 'preview' }
  | {
      mode: 'live';
      /** `host:port` of the gateway, for display. */
      gateway: string;
      /** `server`: the console holds the token. `operator`: each operator signs in. */
      auth: 'server' | 'operator';
      signed_in: boolean;
    };

/** `ok` normal, `warn` caution or last-known-good, `danger` stop or out, `off` nothing to report. */
export type Tone = 'ok' | 'warn' | 'danger' | 'off';

export interface L10n {
  ja: string;
  en: string;
}

export interface PublicKeyInfo {
  algorithm: string;
  key_id: string;
  public_key: string;
}

export interface Session {
  actor: string;
  signing_key: PublicKeyInfo;
}

export interface CatalogStatus {
  published: boolean;
  signature_valid: boolean;
  error: string | null;
  generated_at: string | null;
  station_count: number;
  etag: string | null;
  key: PublicKeyInfo;
}

export interface PackageRef {
  sha256: string;
  content_hash: string | null;
  size_bytes: number;
  schema_version: string;
  generated_at: string | null;
  ingested_at_ms: number;
  /** `[lon, lat, elev_m]` */
  anchor: [number, number, number];
  bounds: [number, number, number, number];
}

export interface Station {
  id: string;
  name: L10n;
  floor_map: Record<string, string>;
  fare_zone_map: Record<string, string>;
  package: PackageRef | null;
  created_at_ms: number;
  updated_at_ms: number;
}

export interface AlignmentSummary {
  version: number;
  rms_m: number;
  max_residual_m: number;
  control_points: number;
  saved_at_ms: number;
  saved_by: string;
}

export type SnapOutcome = 'helmert' | 'snapped' | 'no_target_in_reach' | 'floor_unresolved' | 'external' | 'unplaced';

export interface SnapAuditRow {
  entity_id: string;
  name: string;
  floor_code: string;
  level_id: string | null;
  rflag: number | null;
  precision_m: number | null;
  outcome: SnapOutcome;
  target_id: string | null;
  distance_m: number | null;
}

export interface Publication {
  station_id: string;
  published_at_ms: number;
  actor: string;
  package_sha256: string;
  alignment_version: number;
  alignment_rms_m: number;
  directory_sha256: string;
  facility_count: number;
  store_count: number;
  upstream_as_of_ms: number;
  upstream_stale: boolean;
  snap_audit: SnapAuditRow[];
  warnings: string[];
}

export type HealthStatus = 'unknown' | 'ok' | 'degraded';

export interface UpstreamHealth {
  status: HealthStatus;
  last_attempt_at_ms: number | null;
  last_success_at_ms: number | null;
  last_error: string | null;
  last_error_message: string | null;
  consecutive_failures: number;
}

export interface StationRollout {
  station: Station;
  alignment: AlignmentSummary | null;
  publication: Publication | null;
  upstream: UpstreamHealth;
  upstream_provider: string | null;
  last_known_good_at_ms: number | null;
  active_overrides: number;
}

export interface LevelInfo {
  level_id: string;
  short_name: string;
  ordinal: number;
}

export interface AssetInfo {
  asset_id: string;
  kind: 'elevator' | 'escalator' | 'stairs' | 'ramp' | 'moving_walkway' | 'gate' | string;
  from_floor: string | null;
  to_floor: string | null;
  step_free: boolean;
  reversible: boolean;
}

export interface StationDetail extends StationRollout {
  levels: LevelInfo[];
  assets: AssetInfo[];
}

export interface StationsResponse {
  stations: StationRollout[];
  catalog: CatalogStatus;
}

export interface ControlPoint {
  id: string;
  label: string | null;
  /** Upstream `EPSG:3857` metres. */
  source_x: number;
  source_y: number;
  /** Canonical WGS84 degrees from the `.knznav` package. */
  target_lon: number;
  target_lat: number;
  enabled: boolean;
}

export interface HelmertParams {
  tx_m: number;
  ty_m: number;
  scale: number;
  rotation_rad: number;
}

export interface Residual {
  east_m: number;
  north_m: number;
  norm_m: number;
}

export interface PointReport {
  id: string;
  label: string | null;
  enabled: boolean;
  source_enu: [number, number];
  target_enu: [number, number];
  aligned_enu: [number, number];
  residual: Residual;
}

export interface AlignmentReport {
  params: HelmertParams;
  rotation_deg: number;
  rms_m: number;
  max_residual_m: number;
  gate_m: number;
  passes_gate: boolean;
  used_points: number;
  points: PointReport[];
  warnings: string[];
}

export interface SavedAlignment {
  station_id: string;
  version: number;
  control_points: ControlPoint[];
  params: HelmertParams;
  rms_m: number;
  max_residual_m: number;
  saved_at_ms: number;
  saved_by: string;
}

export interface AlignmentView {
  saved: SavedAlignment | null;
  report: AlignmentReport | null;
  snap_audit: SnapAuditRow[];
}

export type OverrideKind =
  | { kind: 'outage'; asset_id: string; status: 'out_of_service' | 'operational' }
  | { kind: 'direction'; asset_id: string; direction: 'forward' | 'reverse' }
  | { kind: 'congestion'; level_id: string; multiplier: number };

export type NewOverride = OverrideKind & { reason: string; ttl_seconds?: number };

export type EmergencyOverride = OverrideKind & {
  id: string;
  station_id: string;
  reason: string;
  actor: string;
  created_at_ms: number;
  expires_at_ms: number;
  cleared_at_ms: number | null;
  cleared_by: string | null;
};

export interface PublishReport {
  publication: Publication;
  upstream: UpstreamHealth;
  catalog: CatalogStatus;
}

export interface AuditEntry {
  seq: number;
  at_ms: number;
  actor: string;
  action: string;
  station_id: string | null;
  detail: Record<string, unknown>;
  prev_hash: string;
  hash: string;
}

export interface AuditPage {
  entries: AuditEntry[];
  chain_intact: boolean;
  first_broken_seq: number | null;
  total: number;
}

export interface AuditFilter {
  station_id?: string;
  action?: string;
  actor?: string;
  before_seq?: number;
  limit?: number;
}

/** A published CDN document, exactly as served. */
export interface CdnDocument {
  text: string;
  etag: string | null;
  cacheControl: string | null;
}

export type UpstreamFault = 'none' | 'unavailable' | 'hang';

/** The demo gateway's mock upstream; absent on a production gateway. */
export interface DrillState {
  fault: UpstreamFault;
  requests: number;
}

/** `overlay.json` — the document `knz-core` consumes. */
export interface OverlayDoc {
  schema_version: number;
  station_id: string;
  generated_at: string;
  /** Strictly increasing per station; clients order overlays by it. */
  overlay_seq?: number;
  valid_until: string;
  outages: { asset_id: string; status: string; reason?: string; since?: string; until?: string; source?: string }[];
  directions: { asset_id: string; direction: string; reason?: string; until?: string }[];
  congestion: { level_id: string; multiplier: number; reason?: string; until?: string }[];
  operation_banners: { line_code: string; line_name: L10n; status: string; status_label: L10n; message: L10n; updated_at?: string | null }[];
  upstream: { banners: 'live' | 'last_known_good' | 'none' | string; as_of?: string | null };
}
