/** What an audit entry says, for the activity log and the audit table. */

import { bytes, shortHash, ttl } from './format.ts';
import { RMS_GATE_M } from './helmert.ts';
import type { Lang, StringKey, Vars } from './strings.ts';
import type { AuditEntry, Tone } from './types.ts';

type Translate = (key: StringKey, vars?: Vars) => string;

/** How a value is set: a measurement, an identifier, or words. */
export interface Fact {
  label: string;
  value: string;
  kind: 'fig' | 'id' | 'text';
}

const text = (value: unknown): string => (typeof value === 'string' || typeof value === 'number' ? String(value) : '');

/** The asset or level an override entry is about. */
export function auditTarget({ detail }: AuditEntry): string {
  return text(detail.asset_id ?? detail.level_id ?? detail.target);
}

export function auditAction({ action, detail }: AuditEntry, t: Translate): { tone: Tone; label: string } {
  switch (action) {
    case 'package.ingested':
      return { tone: 'ok', label: t(detail.replaces ? 'audit.action.packageReplaced' : 'audit.action.packageIngested') };
    case 'station.maps_updated':
      return { tone: 'ok', label: t('audit.action.mapsUpdated') };
    case 'alignment.saved':
      return { tone: 'ok', label: t('audit.action.alignmentSaved', { version: text(detail.version) }) };
    case 'alignment.rejected':
      return { tone: 'danger', label: t('audit.action.alignmentRejected') };
    case 'override.created':
      if (detail.kind === 'direction') return { tone: 'warn', label: t('audit.action.direction') };
      if (detail.kind === 'congestion') return { tone: 'warn', label: t('audit.action.congestion') };
      return detail.status === 'operational' ? { tone: 'ok', label: t('audit.action.forcedOperational') } : { tone: 'danger', label: t('audit.action.outage') };
    case 'override.cleared':
      return { tone: 'ok', label: t('audit.action.cleared') };
    case 'publish.succeeded':
      return detail.upstream === 'last_known_good'
        ? { tone: 'warn', label: t('audit.action.publishedStale') }
        : { tone: 'ok', label: t('audit.action.published') };
    case 'publish.refused':
      return { tone: 'danger', label: t('audit.action.publishRefused') };
    default:
      return { tone: 'off', label: action };
  }
}

const DETAIL_LABELS: Record<string, StringKey> = {
  rms_mm: 'audit.field.rms',
  max_residual_mm: 'audit.field.maxResidual',
  gate_mm: 'audit.field.gate',
  points: 'audit.field.points',
  version: 'audit.field.version',
  sha256: 'audit.field.package',
  package_sha256: 'audit.field.package',
  directory_sha256: 'audit.field.directory',
  size_bytes: 'audit.field.size',
  replaces: 'audit.field.replaces',
  ttl_seconds: 'audit.field.ttl',
  override_id: 'audit.field.override',
  created_by: 'audit.field.createdBy',
  floor_codes: 'audit.field.floorCodes',
  fare_zones: 'audit.field.fareZones',
  alignment_version: 'audit.field.alignment',
  facilities: 'audit.field.facilities',
  stores: 'audit.field.stores',
  snapped: 'audit.field.snapped',
  upstream: 'audit.field.upstream',
  reason: 'audit.field.reason',
  asset_id: 'audit.field.asset',
  level_id: 'audit.field.level',
  target: 'audit.field.target',
  kind: 'audit.field.kind',
  status: 'audit.field.status',
  direction: 'audit.field.direction',
  multiplier: 'audit.field.multiplier',
  multiplier_pct: 'audit.field.multiplier',
  code: 'audit.field.code',
};

/** Why the gateway refused, for each code it records under `publish.refused`. */
const REFUSALS: Record<string, StringKey> = {
  alignment_gate_failed: 'audit.refusal.alignmentGate',
  no_alignment: 'audit.refusal.noAlignment',
  no_package: 'audit.refusal.noPackage',
  no_upstream_data: 'audit.refusal.noUpstreamData',
  package_refused: 'audit.refusal.packageRefused',
  invalid_request: 'audit.refusal.invalidRequest',
};

const IDS = new Set(['override_id', 'asset_id', 'level_id', 'target']);

function fact(key: string, value: unknown, t: Translate, lang: Lang, full: boolean): Fact | null {
  if (value === null || value === undefined) return null;
  const label = DETAIL_LABELS[key] ? t(DETAIL_LABELS[key]) : key.replaceAll('_', ' ');
  if (key.endsWith('_mm') && typeof value === 'number') return { label, value: `${(value / 1000).toFixed(3)} m`, kind: 'fig' };
  if (key.endsWith('sha256') && typeof value === 'string') return { label, value: full ? value : shortHash(value), kind: 'id' };
  if (key === 'replaces' && typeof value === 'string') return { label, value: full ? value : shortHash(value), kind: 'id' };
  if (key === 'size_bytes' && typeof value === 'number') return { label, value: bytes(value), kind: 'fig' };
  if (key === 'multiplier_pct' && typeof value === 'number') return { label, value: `×${value / 100}`, kind: 'fig' };
  if (key === 'multiplier' && typeof value === 'number') return { label, value: `×${value}`, kind: 'fig' };
  if (key === 'code' && typeof value === 'string') {
    const refusal = REFUSALS[value];
    return refusal ? { label, value: t(refusal, { gate: RMS_GATE_M.toFixed(1) }), kind: 'text' } : { label, value, kind: 'id' };
  }
  if (key === 'ttl_seconds' && typeof value === 'number') return { label, value: ttl(value, lang), kind: 'fig' };
  if (key === 'alignment_version' || key === 'version') return { label, value: `v${text(value)}`, kind: 'fig' };
  if (key === 'upstream') return { label, value: t(value === 'last_known_good' ? 'upstream.lkg' : 'upstream.live'), kind: 'text' };
  if (key === 'kind')
    return {
      label,
      value: t(value === 'direction' ? 'audit.kind.direction' : value === 'congestion' ? 'audit.kind.congestion' : 'audit.kind.outage'),
      kind: 'text',
    };
  if (key === 'status') return { label, value: t(value === 'operational' ? 'asset.inService' : 'asset.outShort'), kind: 'text' };
  if (key === 'direction') return { label, value: t(value === 'reverse' ? 'asset.reversed' : 'asset.normalDirection'), kind: 'text' };
  if (IDS.has(key)) return { label, value: text(value), kind: 'id' };
  if (typeof value === 'number') return { label, value: String(value), kind: 'fig' };
  return { label, value: typeof value === 'object' ? JSON.stringify(value) : String(value), kind: 'text' };
}

/** The facts worth a place in the table row, most telling first. */
const SUMMARY: Record<string, string[]> = {
  'package.ingested': ['sha256', 'size_bytes'],
  'station.maps_updated': ['floor_codes', 'fare_zones'],
  'alignment.saved': ['rms_mm', 'max_residual_mm', 'points'],
  'alignment.rejected': ['rms_mm', 'gate_mm', 'points'],
  'override.created': ['asset_id', 'level_id', 'multiplier_pct', 'ttl_seconds', 'reason'],
  'override.cleared': ['target', 'created_by'],
  'publish.succeeded': ['alignment_version', 'rms_mm', 'snapped'],
  'publish.refused': ['code', 'rms_mm', 'reason'],
};

/** At most three facts for the summary column. */
export function auditSummary(entry: AuditEntry, t: Translate, lang: Lang): Fact[] {
  const keys = SUMMARY[entry.action] ?? Object.keys(entry.detail);
  return keys
    .map((key) => fact(key, entry.detail[key], t, lang, false))
    .filter((item): item is Fact => item !== null)
    .slice(0, 3);
}

/** Every detail field, in full, for the expanded row. */
export function auditDetails(entry: AuditEntry, t: Translate, lang: Lang): Fact[] {
  return Object.entries(entry.detail)
    .map(([key, value]) => fact(key, value, t, lang, true))
    .filter((item): item is Fact => item !== null);
}
