'use client';

import Link from 'next/link';
import type { ReactNode } from 'react';

import { ago, bytes, clock, shortHash } from '@/lib/format';
import type { AuditEntry } from '@/lib/types';

import { Hash, Icon, type IconName, type Tone } from './ui';

interface Described {
  tone: Tone;
  icon: IconName;
  title: ReactNode;
}

const text = (value: unknown): string => (typeof value === 'string' || typeof value === 'number' ? String(value) : '');

function describe({ action, detail }: AuditEntry): Described {
  const target = <code className="mono">{text(detail.asset_id ?? detail.level_id ?? detail.target)}</code>;
  switch (action) {
    case 'package.ingested':
      return { tone: 'info', icon: 'package', title: detail.replaces ? 'Package replaced' : 'Package ingested' };
    case 'station.maps_updated':
      return { tone: 'neutral', icon: 'layers', title: 'Floor and fare-zone maps updated' };
    case 'alignment.saved':
      return { tone: 'ok', icon: 'target', title: <>Alignment v{text(detail.version)} saved</> };
    case 'alignment.rejected':
      return { tone: 'danger', icon: 'target', title: 'Alignment refused by the RMS gate' };
    case 'override.created':
      if (detail.kind === 'direction')
        return {
          tone: 'warn',
          icon: 'flip',
          title: (
            <>
              Direction of {target} set to {text(detail.direction)}
            </>
          ),
        };
      if (detail.kind === 'congestion')
        return {
          tone: 'warn',
          icon: 'alert',
          title: (
            <>
              Crowding on {target} ×{text(detail.multiplier ?? Number(detail.multiplier_pct) / 100)}
            </>
          ),
        };
      return detail.status === 'operational'
        ? { tone: 'ok', icon: 'check', title: <>{target} forced operational</> }
        : { tone: 'danger', icon: 'alert', title: <>{target} taken out of service</> };
    case 'override.cleared':
      return { tone: 'ok', icon: 'check', title: <>Override on {target} cleared</> };
    case 'publish.succeeded':
      return detail.upstream === 'last_known_good'
        ? { tone: 'warn', icon: 'publish', title: 'Published from last-known-good upstream data' }
        : { tone: 'ok', icon: 'publish', title: 'Published and catalog re-signed' };
    case 'publish.refused':
      return { tone: 'danger', icon: 'publish', title: 'Publish refused' };
    default:
      return { tone: 'neutral', icon: 'list', title: action };
  }
}

const LABELS: Record<string, string> = {
  rms_mm: 'RMS',
  max_residual_mm: 'max residual',
  gate_mm: 'gate',
  sha256: 'sha256',
  package_sha256: 'package',
  directory_sha256: 'directory',
  size_bytes: 'size',
  ttl_seconds: 'TTL',
  override_id: 'override',
  created_by: 'created by',
  floor_codes: 'floor codes',
  fare_zones: 'fare zones',
  alignment_version: 'alignment',
};

/** Shown in the title already, or noise. */
const HIDDEN = new Set(['kind', 'asset_id', 'level_id', 'target', 'status', 'direction', 'replaces', 'version', 'multiplier', 'multiplier_pct']);

function fact(key: string, value: unknown): string | null {
  if (value === null || value === undefined || HIDDEN.has(key)) return null;
  if (key.endsWith('_mm') && typeof value === 'number') return `${(value / 1000).toFixed(3)} m`;
  if (key.endsWith('sha256') && typeof value === 'string') return shortHash(value, 8, 4);
  if (key === 'size_bytes' && typeof value === 'number') return bytes(value);
  if (key === 'ttl_seconds' && typeof value === 'number') return value % 3600 === 0 ? `${value / 3600} h` : `${Math.round(value / 60)} min`;
  if (key === 'alignment_version') return `v${text(value)}`;
  if (key === 'upstream') return value === 'last_known_good' ? 'last-known-good' : text(value);
  return typeof value === 'object' ? JSON.stringify(value) : String(value);
}

function Facts({ entry }: { entry: AuditEntry }) {
  const reason = typeof entry.detail.reason === 'string' ? entry.detail.reason : null;
  const facts = Object.entries(entry.detail)
    .filter(([key]) => key !== 'reason')
    .map(([key, value]) => [LABELS[key] ?? key.replaceAll('_', ' '), fact(key, value)] as const)
    .filter((pair): pair is readonly [string, string] => pair[1] !== null);
  if (!reason && facts.length === 0) return null;
  return (
    <div className="event__detail">
      {reason && <span>“{reason}”</span>}
      {facts.map(([label, value]) => (
        <span key={label}>
          {label}
          <b>{value}</b>
        </span>
      ))}
    </div>
  );
}

/** One audit entry. `compact` drops the time column and the hash chain, for side panels. */
export function AuditEvent({ entry, now, compact = false, showStation = true }: { entry: AuditEntry; now: number; compact?: boolean; showStation?: boolean }) {
  const { tone, icon, title } = describe(entry);
  const body = (
    <div>
      <div className="event__line">
        <b>{title}</b>
        {showStation && entry.station_id && (
          <Link href={`/stations/${entry.station_id}`} className="mono muted">
            {entry.station_id}
          </Link>
        )}
        <span className="muted">
          by <span className="mono">{entry.actor}</span>
          {compact && ` · ${ago(entry.at_ms, now)}`}
        </span>
      </div>
      <Facts entry={entry} />
    </div>
  );
  const glyph = (
    <span className="event__glyph" data-tone={tone}>
      <Icon name={icon} size={13} />
    </span>
  );
  if (compact) {
    return (
      <li className="event event--compact">
        {glyph}
        <div className="event__line">
          <b>{title}</b>
          <span className="muted">
            <span className="mono">#{entry.seq}</span> · <span className="mono">{entry.actor}</span> · {ago(entry.at_ms, now)}
          </span>
        </div>
      </li>
    );
  }
  return (
    <li className="event">
      <time className="event__time mono" dateTime={new Date(entry.at_ms).toISOString()} title={ago(entry.at_ms, now)}>
        {clock(entry.at_ms)}
      </time>
      {glyph}
      {body}
      <div className="event__chain">
        <span className="mono">#{entry.seq}</span>
        <Hash value={entry.hash} head={8} tail={4} copy={false} />
      </div>
    </li>
  );
}
