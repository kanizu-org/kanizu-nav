/**
 * The seeded preview: a `GatewayClient` that runs in the browser on a
 * snapshot captured from a demo gateway (`npm run capture:seed`). Every
 * station, shop and coordinate in it is synthetic.
 *
 * It mutates its own in-memory copy, so the console's flows — toggling a
 * control point, tripping an outage, publishing — behave as they do live,
 * and reset on reload.
 */

import { GatewayError, type GatewayClient } from '../gateway';
import { evaluate, HelmertError } from '../helmert';
import type {
  AlignmentReport,
  AlignmentView,
  AuditEntry,
  AuditFilter,
  AuditPage,
  CdnDocument,
  ControlPoint,
  DrillState,
  EmergencyOverride,
  NewOverride,
  OverlayDoc,
  PublishReport,
  SavedAlignment,
  Session,
  StationDetail,
  StationsResponse,
  UpstreamFault,
} from '../types';
import seedJson from './seed.json';

interface Seed {
  captured_at_ms: number;
  session: Session;
  stations: StationsResponse;
  details: Record<string, StationDetail>;
  alignments: Record<string, AlignmentView>;
  overrides: Record<string, EmergencyOverride[]>;
  overlays: Record<string, OverlayDoc>;
  audit: AuditEntry[];
  catalog: CdnDocument;
}

const OVERLAY_TTL_MS = 5 * 60_000;
const RFC3339 = /^\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z$/;

const rfc3339 = (ms: number) => new Date(ms).toISOString().replace(/\.\d{3}Z$/, 'Z');

/** Moves every timestamp in the seed by `delta`, so "4 minutes ago" stays true whenever the preview is opened. */
function shiftTimes<T>(value: T, delta: number, key = ''): T {
  if (typeof value === 'number') return (key.endsWith('_ms') ? value + delta : value) as T;
  if (typeof value === 'string') return (RFC3339.test(value) ? rfc3339(Date.parse(value) + delta) : value) as T;
  if (Array.isArray(value)) return value.map((item) => shiftTimes(item, delta, key)) as T;
  if (value && typeof value === 'object') {
    return Object.fromEntries(Object.entries(value).map(([name, item]) => [name, shiftTimes(item, delta, name)])) as T;
  }
  return value;
}

async function sha256Hex(text: string): Promise<string> {
  const digest = new Uint8Array(await crypto.subtle.digest('SHA-256', new TextEncoder().encode(text)));
  return Array.from(digest, (byte) => byte.toString(16).padStart(2, '0')).join('');
}

const mm = (metres: number) => Math.round(metres * 1000);

export class PreviewGateway implements GatewayClient {
  readonly mode = 'preview' as const;
  readonly origin = null;
  private readonly state: Seed;
  private fault: UpstreamFault = 'none';
  private requests = 134;

  constructor() {
    const seed = seedJson as unknown as Seed;
    // The catalog is signed: its bytes are served untouched.
    const { catalog, ...rest } = seed;
    this.state = { ...shiftTimes(structuredClone(rest), Date.now() - seed.captured_at_ms - 4 * 60_000), catalog };
  }

  /** A short pause, so loading states are visible and ordering bugs surface. */
  private async settle<T>(value: T): Promise<T> {
    await new Promise((resolve) => setTimeout(resolve, 90));
    return structuredClone(value);
  }

  private detail(id: string): StationDetail {
    const detail = this.state.details[id];
    if (!detail) throw new GatewayError(404, 'unknown_station', `no station \`${id}\``);
    return detail;
  }

  private activeOverrides(id: string): EmergencyOverride[] {
    const now = Date.now();
    return (this.state.overrides[id] ?? []).filter((ovr) => ovr.cleared_at_ms === null && ovr.expires_at_ms > now);
  }

  private async append(action: string, stationId: string | null, detail: Record<string, unknown>): Promise<void> {
    const last = this.state.audit[0];
    const entry = { seq: (last?.seq ?? 0) + 1, at_ms: Date.now(), actor: this.state.session.actor, action, station_id: stationId, detail };
    const prev_hash = last?.hash ?? '0'.repeat(64);
    this.state.audit.unshift({ ...entry, prev_hash, hash: await sha256Hex(`${prev_hash}\n${JSON.stringify(entry)}`) });
  }

  session = () => this.settle(this.state.session);

  stations(): Promise<StationsResponse> {
    const stations = Object.values(this.state.details).map(({ levels: _levels, assets: _assets, ...rollout }) => ({
      ...rollout,
      active_overrides: this.activeOverrides(rollout.station.id).length,
    }));
    stations.sort((a, b) => a.station.id.localeCompare(b.station.id));
    return this.settle({ stations, catalog: this.state.stations.catalog });
  }

  station = (id: string) => this.settle({ ...this.detail(id), active_overrides: this.activeOverrides(id).length });

  alignment(id: string): Promise<AlignmentView> {
    this.detail(id);
    return this.settle(this.state.alignments[id] ?? { saved: null, report: null, snap_audit: [] });
  }

  private solve(id: string, points: ControlPoint[]): AlignmentReport {
    const anchor = this.detail(id).station.package?.anchor;
    if (!anchor) throw new GatewayError(409, 'no_package', `station \`${id}\` has no package`);
    try {
      return evaluate(anchor, points);
    } catch (error) {
      if (error instanceof HelmertError) throw new GatewayError(422, 'invalid_request', error.message);
      throw error;
    }
  }

  testAlignment = (id: string, points: ControlPoint[]) => this.settle(this.solve(id, points));

  async saveAlignment(id: string, points: ControlPoint[]): Promise<{ saved: SavedAlignment; report: AlignmentReport }> {
    const report = this.solve(id, points);
    if (!report.passes_gate) {
      await this.append('alignment.rejected', id, { rms_mm: mm(report.rms_m), gate_mm: mm(report.gate_m), points: report.used_points });
      throw new GatewayError(
        422,
        'alignment_gate_failed',
        `the alignment's RMS residual of ${report.rms_m.toFixed(3)} m does not pass the ${report.gate_m} m gate`,
        { report },
      );
    }
    const view = (this.state.alignments[id] ??= { saved: null, report: null, snap_audit: [] });
    const saved: SavedAlignment = {
      station_id: id,
      version: (view.saved?.version ?? 0) + 1,
      control_points: structuredClone(points),
      params: report.params,
      rms_m: report.rms_m,
      max_residual_m: report.max_residual_m,
      saved_at_ms: Date.now(),
      saved_by: this.state.session.actor,
    };
    view.saved = saved;
    view.report = report;
    this.detail(id).alignment = {
      version: saved.version,
      rms_m: saved.rms_m,
      max_residual_m: saved.max_residual_m,
      control_points: report.used_points,
      saved_at_ms: saved.saved_at_ms,
      saved_by: saved.saved_by,
    };
    await this.append('alignment.saved', id, {
      version: saved.version,
      rms_mm: mm(saved.rms_m),
      max_residual_mm: mm(saved.max_residual_m),
      points: report.used_points,
    });
    return this.settle({ saved, report });
  }

  overrides(id: string): Promise<EmergencyOverride[]> {
    this.detail(id);
    return this.settle(this.state.overrides[id] ?? []);
  }

  async createOverride(id: string, request: NewOverride): Promise<EmergencyOverride> {
    const detail = this.detail(id);
    const { reason, ttl_seconds, ...kind } = request;
    if (!reason.trim() || reason.trim().length > 200) throw new GatewayError(422, 'invalid_request', 'a reason of 1 to 200 characters is required');
    const ttl = ttl_seconds ?? 4 * 3600;
    if (ttl < 60 || ttl > 7 * 86_400) throw new GatewayError(422, 'invalid_request', 'ttl_seconds must be between 60 and 604800');
    if (kind.kind === 'congestion') {
      if (!detail.levels.some((level) => level.level_id === kind.level_id))
        throw new GatewayError(422, 'invalid_request', `\`${kind.level_id}\` is not a level of this station's package`);
    } else {
      const asset = detail.assets.find((candidate) => candidate.asset_id === kind.asset_id);
      if (!asset) throw new GatewayError(422, 'invalid_request', `\`${kind.asset_id}\` is not an asset of this station's package`);
      if (kind.kind === 'direction' && !asset.reversible) throw new GatewayError(422, 'invalid_request', `\`${kind.asset_id}\` is not reversible`);
    }
    const now = Date.now();
    const id6 = Array.from(crypto.getRandomValues(new Uint8Array(6)), (byte) => byte.toString(16).padStart(2, '0')).join('');
    const created = {
      ...kind,
      id: `ovr-${id6}`,
      station_id: id,
      reason: reason.trim(),
      actor: this.state.session.actor,
      created_at_ms: now,
      expires_at_ms: now + ttl * 1000,
      cleared_at_ms: null,
      cleared_by: null,
    } as EmergencyOverride;
    // Newest first, as the gateway's repositories list them.
    (this.state.overrides[id] ??= []).unshift(created);
    // As the gateway records it: the multiplier as a whole percentage, never a float.
    const target = kind.kind === 'congestion' ? { kind: kind.kind, level_id: kind.level_id, multiplier_pct: Math.round(kind.multiplier * 100) } : kind;
    await this.append('override.created', id, { ...target, override_id: created.id, reason: created.reason, ttl_seconds: ttl });
    return this.settle(created);
  }

  async clearOverride(id: string, overrideId: string): Promise<EmergencyOverride> {
    const found = (this.state.overrides[id] ?? []).find((ovr) => ovr.id === overrideId && ovr.cleared_at_ms === null);
    if (!found) throw new GatewayError(404, 'unknown_override', `no active override \`${overrideId}\``);
    found.cleared_at_ms = Date.now();
    found.cleared_by = this.state.session.actor;
    await this.append('override.cleared', id, {
      override_id: found.id,
      target: found.kind === 'congestion' ? found.level_id : found.asset_id,
      created_by: found.actor,
    });
    return this.settle(found);
  }

  async publish(id: string): Promise<PublishReport> {
    const detail = this.detail(id);
    if (!detail.alignment || !detail.publication) {
      await this.append('publish.refused', id, { code: 'no_alignment' });
      throw new GatewayError(409, 'no_alignment', `station \`${id}\` has no saved alignment`);
    }
    const now = Date.now();
    const stale = this.fault !== 'none';
    detail.publication = {
      ...detail.publication,
      published_at_ms: now,
      actor: this.state.session.actor,
      alignment_version: detail.alignment.version,
      alignment_rms_m: detail.alignment.rms_m,
      upstream_stale: stale,
      upstream_as_of_ms: stale ? detail.publication.upstream_as_of_ms : now,
    };
    this.touchUpstream(detail, now);
    await this.append('publish.succeeded', id, {
      package_sha256: detail.publication.package_sha256,
      alignment_version: detail.publication.alignment_version,
      rms_mm: mm(detail.publication.alignment_rms_m),
      facilities: detail.publication.facility_count,
      stores: detail.publication.store_count,
      snapped: detail.publication.snap_audit.filter((row) => row.outcome === 'snapped').length,
      upstream: stale ? 'last_known_good' : 'live',
      directory_sha256: detail.publication.directory_sha256,
    });
    return this.settle({ publication: detail.publication, upstream: detail.upstream, catalog: this.state.stations.catalog });
  }

  audit(filter: AuditFilter): Promise<AuditPage> {
    const matches = (entry: AuditEntry) =>
      (!filter.station_id || entry.station_id === filter.station_id) &&
      (!filter.action || entry.action === filter.action || entry.action.startsWith(`${filter.action}.`)) &&
      (!filter.actor || entry.actor === filter.actor) &&
      (filter.before_seq === undefined || entry.seq < filter.before_seq);
    const entries = this.state.audit.filter(matches).slice(0, Math.min(filter.limit ?? 200, 1000));
    return this.settle({ entries, chain_intact: true, first_broken_seq: null, total: this.state.audit.length });
  }

  catalog = () => this.settle(this.state.catalog);

  overlay(id: string): Promise<CdnDocument | null> {
    this.detail(id);
    const seeded = this.state.overlays[id];
    const now = Date.now();
    const doc: OverlayDoc = {
      schema_version: 1,
      station_id: id,
      generated_at: rfc3339(now),
      valid_until: rfc3339(now + OVERLAY_TTL_MS),
      outages: [],
      directions: [],
      congestion: [],
      operation_banners: seeded?.operation_banners ?? [],
      upstream: { banners: this.fault === 'none' ? 'live' : 'last_known_good', as_of: seeded?.upstream.as_of ?? null },
    };
    for (const ovr of this.activeOverrides(id)) {
      const until = rfc3339(ovr.expires_at_ms);
      if (ovr.kind === 'outage')
        doc.outages.push({ asset_id: ovr.asset_id, status: ovr.status, reason: ovr.reason, since: rfc3339(ovr.created_at_ms), until, source: 'ops_override' });
      else if (ovr.kind === 'direction') doc.directions.push({ asset_id: ovr.asset_id, direction: ovr.direction, reason: ovr.reason, until });
      else doc.congestion.push({ level_id: ovr.level_id, multiplier: ovr.multiplier, reason: ovr.reason, until });
    }
    return this.settle({ text: JSON.stringify(doc), etag: null, cacheControl: 'public, max-age=15, must-revalidate' });
  }

  private touchUpstream(detail: StationDetail, now: number): void {
    const failing = this.fault !== 'none';
    detail.upstream = {
      status: failing ? 'degraded' : 'ok',
      last_attempt_at_ms: now,
      last_success_at_ms: failing ? detail.upstream.last_success_at_ms : now,
      last_error: failing ? (this.fault === 'hang' ? 'timeout' : 'unavailable') : null,
      last_error_message: failing ? (this.fault === 'hang' ? 'the upstream did not answer in time' : 'the upstream is unavailable (HTTP 503)') : null,
      consecutive_failures: failing ? detail.upstream.consecutive_failures + 1 : 0,
    };
  }

  drill = () => this.settle<DrillState | null>({ fault: this.fault, requests: this.requests });

  setDrill(fault: UpstreamFault): Promise<DrillState> {
    this.fault = fault;
    this.requests += 2 * Object.keys(this.state.details).length;
    for (const detail of Object.values(this.state.details)) this.touchUpstream(detail, Date.now());
    return this.settle({ fault, requests: this.requests });
  }
}
