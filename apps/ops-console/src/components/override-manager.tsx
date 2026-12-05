'use client';

import Link from 'next/link';
import { useMemo, useState, type ReactNode } from 'react';

import { clock, until } from '@/lib/format';
import { GatewayError } from '@/lib/gateway';
import type { AssetInfo, EmergencyOverride, NewOverride, OverlayDoc } from '@/lib/types';

import { AuditEvent } from './audit-event';
import { useConsole, usePolled } from './shell';
import { Badge, CardSkeleton, Icon, Segmented, type IconName } from './ui';

const TTLS = [
  { value: '1800', label: '30 min' },
  { value: '7200', label: '2 h' },
  { value: '21600', label: '6 h' },
  { value: '86400', label: '24 h' },
] as const;

const DEFAULT_REASON = 'Reported out of service by station staff';
const KIND_ICON: Record<string, IconName> = { elevator: 'elevator', escalator: 'escalator', stairs: 'stairs', fare_gate: 'fare_gate' };
const KIND_LABEL: Record<string, string> = {
  elevator: 'Elevator',
  escalator: 'Escalator',
  stairs: 'Stairs',
  fare_gate: 'Fare gate',
  ramp: 'Ramp',
  moving_walkway: 'Moving walkway',
};
/** The assets an outage is usually about; the rest sit behind a toggle. */
const PRIMARY = new Set(['elevator', 'escalator']);

type AssetOverride = Extract<EmergencyOverride, { asset_id: string }>;

export function OverrideManager({ stationId, assets, now }: { stationId: string; assets: AssetInfo[] | undefined; now: number }) {
  const { client, refresh, notify } = useConsole();
  const overrides = usePolled(`overrides:${stationId}`, (gateway) => gateway.overrides(stationId));
  const latest = usePolled(`audit:${stationId}:latest`, (gateway) => gateway.audit({ station_id: stationId, limit: 1 }));
  const [ttl, setTtl] = useState<(typeof TTLS)[number]['value']>('21600');
  const [reason, setReason] = useState(DEFAULT_REASON);
  const [busy, setBusy] = useState<string | null>(null);
  const [showAll, setShowAll] = useState(false);

  const active = useMemo(() => (overrides.data ?? []).filter((item) => item.cleared_at_ms === null && item.expires_at_ms > now), [overrides.data, now]);
  const forAsset = (assetId: string, kind: 'outage' | 'direction') =>
    active.find((item): item is AssetOverride => item.kind === kind && item.asset_id === assetId) ?? null;

  const act = async (assetId: string, run: () => Promise<unknown>, done: string) => {
    setBusy(assetId);
    try {
      await run();
      notify('ok', done, 'Live in overlay.json now, and recorded in the audit log.');
    } catch (error) {
      notify('danger', `${assetId} was not changed`, error instanceof GatewayError ? error.message : 'The request failed.');
    } finally {
      setBusy(null);
      refresh();
    }
  };
  const create = (request: NewOverride, done: string) =>
    act('asset_id' in request ? request.asset_id : '', () => client.createOverride(stationId, request), done);
  const clear = (item: AssetOverride, done: string) => act(item.asset_id, () => client.clearOverride(stationId, item.id), done);
  const common = { reason: reason.trim(), ttl_seconds: Number(ttl) };
  const reasonMissing = reason.trim().length === 0;

  const primary = (assets ?? []).filter((asset) => PRIMARY.has(asset.kind));
  const secondary = (assets ?? []).filter((asset) => !PRIMARY.has(asset.kind));
  const shown = showAll ? [...primary, ...secondary] : primary;

  return (
    <section className="card" aria-labelledby="overrides-title">
      <header className="card__head">
        <h2 className="card__title" id="overrides-title">
          <Icon name="alert" />
          Emergency overrides
        </h2>
        <div className="card__end">{active.length > 0 ? <Badge tone="danger">{active.length} active</Badge> : <Badge tone="ok">All operational</Badge>}</div>
      </header>

      <div className="ovr-form">
        <span className="micro">Expires after</span>
        <Segmented label="Override time to live" value={ttl} options={TTLS} onChange={setTtl} />
        <label className="micro" htmlFor="override-reason">
          Reason
        </label>
        <input
          id="override-reason"
          className="input"
          value={reason}
          maxLength={200}
          onChange={(event) => setReason(event.target.value)}
          placeholder="Shown to staff and recorded in the audit log"
          aria-invalid={reasonMissing}
        />
      </div>

      {!assets ? (
        <CardSkeleton rows={3} />
      ) : shown.length === 0 ? (
        <p className="empty">This station&apos;s package names no elevators or escalators.</p>
      ) : (
        <ul>
          {shown.map((asset) => {
            const outage = forAsset(asset.asset_id, 'outage');
            const flipped = forAsset(asset.asset_id, 'direction');
            const out = outage?.kind === 'outage' && outage.status === 'out_of_service';
            const floors = asset.from_floor === asset.to_floor ? asset.from_floor : `${asset.from_floor} ⇄ ${asset.to_floor}`;
            return (
              <li key={asset.asset_id} className="asset" data-out={out} data-asset={asset.asset_id}>
                <span className="asset__icon">
                  <Icon name={KIND_ICON[asset.kind] ?? 'layers'} size={18} />
                </span>
                <div style={{ minWidth: 0 }}>
                  <div className="asset__name">
                    {asset.asset_id}
                    <span className="muted" style={{ fontWeight: 500 }}>
                      {floors}
                    </span>
                    {flipped && <Badge tone="warn">Reversed</Badge>}
                  </div>
                  <p className="asset__meta">
                    {out && outage ? (
                      <>
                        Out until {clock(outage.expires_at_ms).slice(0, 5)} · {until(outage.expires_at_ms, now).replace('in ', '')} left
                        <br />
                        <span title={outage.reason}>{outage.reason}</span>
                      </>
                    ) : (
                      <>{KIND_LABEL[asset.kind] ?? asset.kind} · in service</>
                    )}
                  </p>
                </div>
                <div className="asset__actions">
                  {asset.reversible && (
                    <button
                      type="button"
                      className="btn btn--sm"
                      disabled={busy === asset.asset_id || (!flipped && reasonMissing)}
                      title={flipped ? 'Restore the normal running direction' : 'Reverse the running direction'}
                      aria-label={flipped ? `Restore the direction of ${asset.asset_id}` : `Reverse ${asset.asset_id}`}
                      aria-pressed={Boolean(flipped)}
                      onClick={() =>
                        flipped
                          ? clear(flipped, `${asset.asset_id} runs in its normal direction again`)
                          : create({ kind: 'direction', asset_id: asset.asset_id, direction: 'reverse', ...common }, `${asset.asset_id} reversed`)
                      }
                    >
                      <Icon name="flip" size={14} />
                    </button>
                  )}
                  {out && outage ? (
                    <button
                      type="button"
                      className="btn btn--sm"
                      disabled={busy === asset.asset_id}
                      onClick={() => clear(outage, `${asset.asset_id} restored`)}
                    >
                      Restore
                    </button>
                  ) : (
                    <button
                      type="button"
                      className="btn btn--sm btn--danger"
                      disabled={busy === asset.asset_id || reasonMissing}
                      title={
                        reasonMissing ? 'Give a reason first' : `Mark ${asset.asset_id} out of service for ${TTLS.find((item) => item.value === ttl)?.label}`
                      }
                      onClick={() =>
                        create({ kind: 'outage', asset_id: asset.asset_id, status: 'out_of_service', ...common }, `${asset.asset_id} taken out of service`)
                      }
                    >
                      Out of service
                    </button>
                  )}
                </div>
              </li>
            );
          })}
        </ul>
      )}
      <div className="ovr-latest">
        {latest.data?.entries[0] && (
          <ol aria-label="Latest audit entry for this station">
            <AuditEvent entry={latest.data.entries[0]} now={now} compact showStation={false} />
          </ol>
        )}
        <div className="ovr-latest__foot">
          {secondary.length > 0 && (
            <button type="button" onClick={() => setShowAll((value) => !value)} aria-expanded={showAll}>
              {showAll ? 'Elevators and escalators only' : `Show ${secondary.length} more assets`}
            </button>
          )}
          <Link href={`/audit?station=${stationId}`}>Audit log →</Link>
        </div>
      </div>
    </section>
  );
}

const OVERRIDE_ARRAYS = /^ {2}"(outages|directions|congestion)": \[$/;

/** Pretty-prints the overlay and marks the lines that an override put there. */
function overlayLines(text: string): { text: string; hit: boolean }[] {
  let doc: OverlayDoc;
  try {
    doc = JSON.parse(text) as OverlayDoc;
  } catch {
    return [{ text, hit: false }];
  }
  let inside = false;
  return JSON.stringify(doc, null, 2)
    .split('\n')
    .map((line) => {
      if (OVERRIDE_ARRAYS.test(line)) {
        inside = true;
        return { text: line, hit: false };
      }
      if (inside && /^ {2}\],?$/.test(line)) inside = false;
      return { text: line, hit: inside };
    });
}

const TOKEN = /("(?:[^"\\]|\\.)*")(\s*:)?|(-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?|true|false|null)/g;

function Highlighted({ line }: { line: string }) {
  const parts: ReactNode[] = [];
  let last = 0;
  for (const match of line.matchAll(TOKEN)) {
    const index = match.index;
    if (index > last) parts.push(line.slice(last, index));
    if (match[1] !== undefined) {
      parts.push(
        <span key={index} className={match[2] ? 'k' : 's'}>
          {match[1]}
        </span>,
      );
      if (match[2]) parts.push(match[2]);
    } else {
      parts.push(
        <span key={index} className="n">
          {match[3]}
        </span>,
      );
    }
    last = index + match[0].length;
  }
  if (last < line.length) parts.push(line.slice(last));
  return <>{parts}</>;
}

/** The public `overlay.json`, refetched the way a client app polls it. */
export function OverlayPreview({ stationId, now }: { stationId: string; now: number }) {
  const overlay = usePolled(`overlay:${stationId}`, (gateway) => gateway.overlay(stationId), 4000);
  const lines = useMemo(() => (overlay.data ? overlayLines(overlay.data.text) : []), [overlay.data]);
  const doc = useMemo(() => {
    try {
      return overlay.data ? (JSON.parse(overlay.data.text) as OverlayDoc) : null;
    } catch {
      return null;
    }
  }, [overlay.data]);
  const validUntil = doc ? Date.parse(doc.valid_until) : null;
  return (
    <section className="card" aria-labelledby="overlay-title">
      <header className="card__head">
        <h2 className="card__title" id="overlay-title">
          <Icon name="code" />
          overlay.json
        </h2>
        <div className="card__end">
          {doc && validUntil !== null && (
            <Badge tone={validUntil > now ? 'ok' : 'danger'}>{validUntil > now ? `valid ${until(validUntil, now).replace('in ', '')}` : 'expired'}</Badge>
          )}
        </div>
      </header>
      <div className="cdn-line" title={overlay.data?.etag ? `ETag ${overlay.data.etag}` : undefined}>
        <span className="verb">GET</span>
        <span className="coord">/cdn/stations/{stationId}/overlay.json</span>
      </div>
      {overlay.data === undefined ? (
        <CardSkeleton rows={4} />
      ) : overlay.data === null ? (
        <p className="empty">Not published yet. Publish the station to create its overlay.</p>
      ) : (
        <pre className="code" tabIndex={0} aria-label="Published overlay.json, formatted">
          {lines.map((line, index) => (
            <div key={index} className="ln" data-hit={line.hit}>
              <Highlighted line={line.text} />
            </div>
          ))}
        </pre>
      )}
      {overlay.data?.cacheControl && (
        <div className="cdn-line cdn-line--foot">
          <span className="micro">Cache-Control</span>
          <span className="coord">{overlay.data.cacheControl}</span>
        </div>
      )}
    </section>
  );
}
