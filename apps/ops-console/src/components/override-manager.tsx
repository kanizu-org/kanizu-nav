'use client';

import Link from 'next/link';
import { useMemo, useState, type FormEvent, type ReactNode } from 'react';

import { clock, hourMinute, span, ttl as ttlLabel } from '@/lib/format';
import { GatewayError } from '@/lib/gateway';
import { activeOutages, isActive } from '@/lib/overrides';
import type { StringKey } from '@/lib/strings';
import type { AssetInfo, EmergencyOverride, OverlayDoc } from '@/lib/types';

import { useLocale } from './locale';
import { useConsole, usePolled } from './shell';
import { Fig, Hash, Loading, Segmented, Status } from './ui';

const TTLS = ['1800', '7200', '21600', '86400'] as const;
type Ttl = (typeof TTLS)[number];

const KIND_LABEL: Record<string, StringKey> = {
  elevator: 'asset.kind.elevator',
  escalator: 'asset.kind.escalator',
  stairs: 'asset.kind.stairs',
  fare_gate: 'asset.kind.fareGate',
  ramp: 'asset.kind.ramp',
  moving_walkway: 'asset.kind.walkway',
};
/** The assets an outage is usually about; the rest sit behind a toggle. */
const PRIMARY = new Set(['elevator', 'escalator']);

type AssetOverride = Extract<EmergencyOverride, { asset_id: string }>;

/**
 * The one change an operator has begun but not confirmed. `outage` and
 * `reverse` publish something riders will see; `restore` and `normal` take
 * it back.
 */
export interface Armed {
  assetId: string;
  action: 'outage' | 'reverse' | 'restore' | 'normal';
}

interface Props {
  stationId: string;
  assets: AssetInfo[] | undefined;
  now: number;
  armed: Armed | null;
  onArm: (armed: Armed | null) => void;
}

/**
 * Emergency overrides, in three steps: arm a row, confirm with an expiry
 * and a reason, then ten seconds in which the change can be undone.
 */
export function OverrideManager({ stationId, assets, now, armed, onArm }: Props) {
  const { client, refresh, notify } = useConsole();
  const { t, lang } = useLocale();
  const overrides = usePolled(`overrides:${stationId}`, (gateway) => gateway.overrides(stationId));
  const [busy, setBusy] = useState(false);
  const [showAll, setShowAll] = useState(false);

  const active = useMemo(() => (overrides.data ?? []).filter((item) => isActive(item, now)), [overrides.data, now]);
  const directionFor = (assetId: string) => active.find((item): item is AssetOverride => item.kind === 'direction' && item.asset_id === assetId) ?? null;

  const run = async (assetId: string, work: () => Promise<void>) => {
    setBusy(true);
    try {
      await work();
      onArm(null);
    } catch (error) {
      notify('danger', t('override.failed', { id: assetId }), error instanceof GatewayError ? error.message : undefined);
    } finally {
      setBusy(false);
      refresh();
    }
  };

  /** Publishes at once, because an outage must reach riders now, and offers to take it back. */
  const publish = (assetId: string, action: 'outage' | 'reverse', seconds: number, reason: string) =>
    run(assetId, async () => {
      const created = await client.createOverride(
        stationId,
        action === 'outage'
          ? { kind: 'outage', asset_id: assetId, status: 'out_of_service', reason, ttl_seconds: seconds }
          : { kind: 'direction', asset_id: assetId, direction: 'reverse', reason, ttl_seconds: seconds },
      );
      const undo = () => {
        client
          .clearOverride(stationId, created.id)
          .then(
            () => notify('ok', t('override.undone', { id: assetId })),
            (error: unknown) => notify('danger', t('override.undoFailed', { id: assetId }), error instanceof GatewayError ? error.message : undefined),
          )
          .finally(refresh);
      };
      notify(
        'ok',
        t(action === 'outage' ? 'override.outDone' : 'override.reverseDone', { id: assetId }),
        t('override.until', { time: hourMinute(created.expires_at_ms) }),
        undo,
      );
    });

  /** One at a time: each clear appends to the audit chain. */
  const clear = (assetId: string, items: readonly AssetOverride[], done: StringKey) =>
    run(assetId, async () => {
      for (const item of items) await client.clearOverride(stationId, item.id);
      notify('ok', t(done, { id: assetId }));
    });

  const primary = (assets ?? []).filter((asset) => PRIMARY.has(asset.kind));
  const secondary = (assets ?? []).filter((asset) => !PRIMARY.has(asset.kind));
  const shown = showAll ? [...primary, ...secondary] : primary;

  return (
    <section className="section" aria-labelledby="overrides-title">
      <div className="section__head">
        <h2 className="section__title" id="overrides-title">
          {t('overrides.title')}
        </h2>
        {assets &&
          (active.length > 0 ? (
            <Status tone="danger">
              <Fig>{active.length}</Fig> {t('overrides.active')}
            </Status>
          ) : (
            <Status tone="ok">{t('overrides.none')}</Status>
          ))}
      </div>

      {!assets ? (
        <Loading rows={3} />
      ) : shown.length === 0 ? (
        <p className="empty">{t('overrides.noAssets')}</p>
      ) : (
        <ul className="assets">
          {shown.map((asset) => {
            const outages = activeOutages(active, asset.asset_id, now);
            const flipped = directionFor(asset.asset_id);
            const out = outages[0] ?? null;
            const floors = asset.from_floor === asset.to_floor ? (asset.from_floor ?? '') : `${asset.from_floor}–${asset.to_floor}`;
            const armedHere = armed?.assetId === asset.asset_id ? armed : null;
            const kindLabel = KIND_LABEL[asset.kind];
            return (
              <li key={asset.asset_id} className="asset" data-out={out ? true : undefined} data-asset={asset.asset_id}>
                <div className="asset__row">
                  <div className="asset__what">
                    <p className="asset__id">
                      <code>{asset.asset_id}</code>
                      <span>
                        {kindLabel ? t(kindLabel) : asset.kind} <Fig>{floors}</Fig>
                      </span>
                    </p>
                    <p className="asset__state">
                      {out ? (
                        <Status tone="danger">
                          {t('asset.outUntil')} <Fig>{hourMinute(out.expires_at_ms)}</Fig> · <Fig>{span(out.expires_at_ms - now, lang)}</Fig>
                        </Status>
                      ) : (
                        <Status tone="ok">{t('asset.inService')}</Status>
                      )}
                      {flipped && (
                        <Status tone="warn">
                          {t('asset.reversedUntil')} <Fig>{hourMinute(flipped.expires_at_ms)}</Fig>
                        </Status>
                      )}
                    </p>
                    {out && <p className="asset__reason">{out.reason}</p>}
                    {flipped && <p className="asset__reason">{flipped.reason}</p>}
                  </div>
                  <div className="asset__actions">
                    {asset.reversible && (
                      <button
                        type="button"
                        className="btn"
                        aria-expanded={armedHere?.action === (flipped ? 'normal' : 'reverse')}
                        onClick={() => onArm({ assetId: asset.asset_id, action: flipped ? 'normal' : 'reverse' })}
                      >
                        {flipped ? t('asset.normalDirection') : t('asset.reverse')}
                      </button>
                    )}
                    {out ? (
                      <button
                        type="button"
                        className="btn"
                        aria-expanded={armedHere?.action === 'restore'}
                        onClick={() => onArm({ assetId: asset.asset_id, action: 'restore' })}
                      >
                        {t('asset.restore')}
                      </button>
                    ) : (
                      <button
                        type="button"
                        className="btn btn--stop"
                        aria-expanded={armedHere?.action === 'outage'}
                        onClick={() => onArm({ assetId: asset.asset_id, action: 'outage' })}
                      >
                        {t('asset.takeOut')}
                      </button>
                    )}
                  </div>
                </div>
                {armedHere && (armedHere.action === 'outage' || armedHere.action === 'reverse') && (
                  <ArmedPublish
                    key={`${armedHere.assetId}:${armedHere.action}`}
                    assetId={asset.asset_id}
                    action={armedHere.action}
                    busy={busy}
                    onCancel={() => onArm(null)}
                    onConfirm={(seconds, reason) => publish(asset.asset_id, armedHere.action as 'outage' | 'reverse', seconds, reason)}
                  />
                )}
                {armedHere?.action === 'restore' && out && (
                  <ArmedClear
                    text={t('arm.restoreText', { id: asset.asset_id })}
                    confirm={t('arm.restoreConfirm')}
                    busy={busy}
                    onCancel={() => onArm(null)}
                    onConfirm={() => clear(asset.asset_id, outages, 'override.restored')}
                  />
                )}
                {armedHere?.action === 'normal' && flipped && (
                  <ArmedClear
                    text={t('arm.normalText', { id: asset.asset_id })}
                    confirm={t('arm.normalConfirm')}
                    busy={busy}
                    onCancel={() => onArm(null)}
                    onConfirm={() => clear(asset.asset_id, [flipped], 'override.normalDone')}
                  />
                )}
              </li>
            );
          })}
        </ul>
      )}
      <p className="section__foot">
        {secondary.length > 0 && (
          <button type="button" className="disclosure" onClick={() => setShowAll((value) => !value)} aria-expanded={showAll}>
            {showAll ? t('overrides.fewer') : t('overrides.more', { count: String(secondary.length) })}
          </button>
        )}
        <Link href={`/audit?station=${stationId}`} className="link">
          {t('overrides.audit')}
        </Link>
      </p>
    </section>
  );
}

/** Step two for a change riders will see: an expiry, a reason that must be typed, and the confirm button. */
function ArmedPublish({
  assetId,
  action,
  busy,
  onCancel,
  onConfirm,
}: {
  assetId: string;
  action: 'outage' | 'reverse';
  busy: boolean;
  onCancel: () => void;
  onConfirm: (seconds: number, reason: string) => void;
}) {
  const { t, lang } = useLocale();
  const [seconds, setSeconds] = useState<Ttl>('21600');
  const [reason, setReason] = useState('');
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (reason.trim()) onConfirm(Number(seconds), reason.trim());
  };
  const reasonId = `reason-${assetId}`;
  return (
    <form className="arm" onSubmit={submit} data-armed={action}>
      <div className="arm__field">
        <span className="label">{t('arm.expires')}</span>
        <Segmented
          label={t('arm.expires')}
          value={seconds}
          options={TTLS.map((value) => ({ value, label: ttlLabel(Number(value), lang) }))}
          onChange={setSeconds}
        />
      </div>
      <div className="arm__field">
        <label className="label" htmlFor={reasonId}>
          {t('arm.reason')}
        </label>
        <input
          id={reasonId}
          className="input"
          value={reason}
          maxLength={200}
          required
          autoFocus
          autoComplete="off"
          onChange={(event) => setReason(event.target.value)}
          placeholder={t('arm.reasonPlaceholder')}
        />
      </div>
      <div className="arm__actions">
        <button type="submit" className="btn btn--danger" disabled={busy || reason.trim().length === 0}>
          {busy ? t('arm.publishing') : t(action === 'outage' ? 'arm.publishOutage' : 'arm.publishReverse')}
        </button>
        <button type="button" className="btn" onClick={onCancel}>
          {t('common.cancel')}
        </button>
      </div>
    </form>
  );
}

function ArmedClear({
  text,
  confirm,
  busy,
  onCancel,
  onConfirm,
}: {
  text: string;
  confirm: string;
  busy: boolean;
  onCancel: () => void;
  onConfirm: () => void;
}) {
  const { t } = useLocale();
  return (
    <div className="arm" data-armed="clear">
      <p>{text}</p>
      <div className="arm__actions">
        <button type="button" className="btn btn--primary" disabled={busy} onClick={onConfirm} autoFocus>
          {confirm}
        </button>
        <button type="button" className="btn" onClick={onCancel}>
          {t('common.cancel')}
        </button>
      </div>
    </div>
  );
}

const OVERRIDE_ARRAYS = /^ {2}"(outages|directions|congestion)": \[$/;

/** Pretty-prints the overlay and marks the lines that an override put there. */
function overlayLines(doc: OverlayDoc): { text: string; hit: boolean }[] {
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

function Until({ at }: { at: string | undefined }) {
  const { t } = useLocale();
  const ms = at ? Date.parse(at) : Number.NaN;
  if (Number.isNaN(ms)) return null;
  return (
    <>
      {' '}
      {t('riders.until')} <Fig>{hourMinute(ms)}</Fig>
    </>
  );
}

function Entries({ children }: { children: ReactNode[] }) {
  const { t } = useLocale();
  return children.length === 0 ? <span className="quiet">{t('riders.none')}</span> : <ul className="entries">{children}</ul>;
}

/**
 * What the published `overlay.json` tells a rider's app, in words. It is
 * refetched the way an app polls it, so a change shows here as riders see it.
 */
export function RiderSummary({ stationId, now }: { stationId: string; now: number }) {
  const { t, lang } = useLocale();
  const overlay = usePolled(`overlay:${stationId}`, (gateway) => gateway.overlay(stationId), 4000);
  const doc = useMemo(() => {
    try {
      return overlay.data ? (JSON.parse(overlay.data.text) as OverlayDoc) : null;
    } catch {
      return null;
    }
  }, [overlay.data]);
  const lines = useMemo(() => (doc ? overlayLines(doc) : []), [doc]);
  const validUntil = doc ? Date.parse(doc.valid_until) : null;
  const live = doc?.upstream.banners === 'live';

  return (
    <section className="section" aria-labelledby="riders-title">
      <div className="section__head">
        <h2 className="section__title" id="riders-title">
          {t('riders.title')}
        </h2>
        {validUntil !== null &&
          (validUntil > now ? (
            <Status tone="ok">
              {t('riders.validUntil')} <Fig>{clock(validUntil)}</Fig> · <Fig>{span(validUntil - now, lang)}</Fig>
            </Status>
          ) : (
            <Status tone="danger">
              {t('riders.expired')} <Fig>{clock(validUntil)}</Fig>
            </Status>
          ))}
      </div>
      {overlay.data === undefined ? (
        <Loading rows={4} />
      ) : !doc ? (
        <p className="empty">{t(overlay.data === null ? 'riders.unpublished' : 'riders.unreadable')}</p>
      ) : (
        <>
          <dl className="facts facts--ruled">
            <dt>{t('riders.outages')}</dt>
            <dd>
              <Entries>
                {doc.outages.map((item) => (
                  <li key={item.asset_id}>
                    <Status tone={item.status === 'out_of_service' ? 'danger' : 'ok'}>
                      <code>{item.asset_id}</code>
                      <Until at={item.until} />
                    </Status>
                    {item.reason && <span className="quiet">{item.reason}</span>}
                  </li>
                ))}
              </Entries>
            </dd>
            <dt>{t('riders.directions')}</dt>
            <dd>
              <Entries>
                {doc.directions.map((item) => (
                  <li key={item.asset_id}>
                    <Status tone="warn">
                      <code>{item.asset_id}</code> {t(item.direction === 'reverse' ? 'asset.reversed' : 'asset.normalDirection')}
                      <Until at={item.until} />
                    </Status>
                    {item.reason && <span className="quiet">{item.reason}</span>}
                  </li>
                ))}
              </Entries>
            </dd>
            {doc.congestion.length > 0 && (
              <>
                <dt>{t('riders.crowding')}</dt>
                <dd>
                  <ul className="entries">
                    {doc.congestion.map((item) => (
                      <li key={item.level_id}>
                        <Status tone="warn">
                          <code>{item.level_id}</code> <Fig>{`×${item.multiplier}`}</Fig>
                          <Until at={item.until} />
                        </Status>
                      </li>
                    ))}
                  </ul>
                </dd>
              </>
            )}
            <dt>{t('riders.service')}</dt>
            <dd>
              <ul className="entries">
                <li>
                  <Status tone={live ? 'ok' : doc.upstream.banners === 'none' ? 'off' : 'warn'}>
                    {t(live ? 'upstream.live' : doc.upstream.banners === 'none' ? 'riders.noFeed' : 'upstream.lkg')}
                    {doc.upstream.as_of && (
                      <>
                        {' · '}
                        <Fig>{clock(Date.parse(doc.upstream.as_of))}</Fig>
                      </>
                    )}
                  </Status>
                </li>
                {doc.operation_banners.map((banner) => (
                  <li key={banner.line_code}>
                    {banner.line_name[lang]} <span className="quiet">{banner.status_label[lang]}</span>
                  </li>
                ))}
              </ul>
            </dd>
            <dt>{t('riders.updated')}</dt>
            <dd>
              <Fig>{clock(Date.parse(doc.generated_at))}</Fig>
            </dd>
            {overlay.data?.etag && (
              <>
                <dt>{t('catalog.etag')}</dt>
                <dd>
                  <Hash value={overlay.data.etag.replaceAll('"', '')} head={16} tail={8} />
                </dd>
              </>
            )}
          </dl>
          <details className="raw">
            <summary className="disclosure">{t('riders.raw')}</summary>
            <p className="raw__request">
              <code>GET /cdn/stations/{stationId}/overlay.json</code>
              {overlay.data?.cacheControl && <code>{overlay.data.cacheControl}</code>}
            </p>
            <pre className="raw__code" tabIndex={0} aria-label={t('riders.rawLabel')}>
              {lines.map((line, index) => (
                <span key={index} data-hit={line.hit || undefined}>
                  {line.text}
                  {'\n'}
                </span>
              ))}
            </pre>
          </details>
        </>
      )}
    </section>
  );
}
