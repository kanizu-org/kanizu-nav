'use client';

import Link from 'next/link';
import { useRouter } from 'next/navigation';
import { Fragment, useEffect, useRef, useState } from 'react';

import { ago, metres, signed } from '@/lib/format';
import { GatewayError } from '@/lib/gateway';
import type { StringKey } from '@/lib/strings';
import type { AlignmentReport, ControlPoint, SnapAuditRow, SnapOutcome } from '@/lib/types';

import { useLocale } from './locale';
import { OverrideManager, RiderSummary, type Armed } from './override-manager';
import { ResidualPlot } from './residual-plot';
import { useConsole, useNow, usePolled } from './shell';
import { Fig, Hash, Icon, KeyLegend, Loading, Status, type Tone } from './ui';
import { useRowKeys } from './use-row-keys';

interface Draft {
  /** `stationId:savedVersion` this draft was started from. */
  base: string;
  points: ControlPoint[];
  report: AlignmentReport | null;
  /** Why there is no solve for these points. */
  error: string | null;
}

const enabledSet = (points: readonly ControlPoint[]) =>
  points
    .filter((point) => point.enabled)
    .map((point) => point.id)
    .sort()
    .join(',');

export function StationWorkspace({ stationId }: { stationId: string }) {
  const { client, refresh, notify } = useConsole();
  const { t, lang } = useLocale();
  const router = useRouter();
  const now = useNow();
  const detail = usePolled(`station:${stationId}`, (gateway) => gateway.station(stationId));
  const stations = usePolled('stations', (gateway) => gateway.stations(), 30_000);
  const alignment = usePolled(`alignment:${stationId}`, (gateway) => gateway.alignment(stationId), 15_000);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [hot, setHot] = useState<string | null>(null);
  const [open, setOpen] = useState<ReadonlySet<string>>(new Set());
  const [armed, setArmed] = useState<Armed | null>(null);
  const [working, setWorking] = useState<'save' | 'publish' | null>(null);
  const solveSeq = useRef(0);
  /** A test solve is on its way, so `report` still describes the points before the last toggle. */
  const [solving, setSolving] = useState(false);

  const saved = alignment.data?.saved ?? null;
  const base = `${stationId}:${saved?.version ?? 0}`;
  const loaded = alignment.data !== undefined;
  useEffect(() => {
    if (!alignment.data) return;
    solveSeq.current += 1;
    setSolving(false);
    setDraft({ base, points: alignment.data.saved?.control_points ?? [], report: alignment.data.report, error: null });
    // A new saved version (or another station) restarts the draft; a routine refetch does not.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [base, loaded]);

  const current = draft?.base === base ? draft : null;
  const points = current?.points ?? [];
  const report = current?.report ?? null;
  const dirty = current !== null && saved !== null && enabledSet(points) !== enabledSet(saved.control_points);

  const toggleOpen = (id: string) =>
    setOpen((previous) => {
      const next = new Set(previous);
      if (!next.delete(id)) next.add(id);
      return next;
    });
  const keys = useRowKeys({
    count: points.length,
    onEnter: (index) => points[index] && toggleOpen(points[index].id),
    // An armed override is the more consequential thing to back out of.
    onEscape: () => (armed ? setArmed(null) : setOpen(new Set())),
  });

  const solve = (next: ControlPoint[]) => {
    const seq = ++solveSeq.current;
    setSolving(true);
    setDraft((previous) => (previous ? { ...previous, points: next } : previous));
    client.testAlignment(stationId, next).then(
      (solved) => {
        if (seq !== solveSeq.current) return;
        setSolving(false);
        setDraft((previous) => (previous ? { ...previous, report: solved, error: null } : previous));
      },
      (error: unknown) => {
        if (seq !== solveSeq.current) return;
        setSolving(false);
        setDraft((previous) => (previous ? { ...previous, error: error instanceof Error ? error.message : t('align.solveFailed') } : previous));
      },
    );
  };
  const toggle = (id: string) => solve(points.map((point) => (point.id === id ? { ...point, enabled: !point.enabled } : point)));
  const reset = () => {
    if (!alignment.data) return;
    solveSeq.current += 1;
    setSolving(false);
    setDraft({ base, points: saved?.control_points ?? [], report: alignment.data.report, error: null });
  };

  const save = async () => {
    setWorking('save');
    try {
      const result = await client.saveAlignment(stationId, points);
      notify('ok', t('align.saved', { version: String(result.saved.version) }), t('align.savedNext'));
    } catch (error) {
      const refused = error instanceof GatewayError && error.code === 'alignment_gate_failed';
      notify('danger', t(refused ? 'align.refused' : 'align.saveFailed'), error instanceof Error ? error.message : undefined);
    } finally {
      setWorking(null);
      refresh();
    }
  };

  const station = detail.data?.station;
  const publish = async () => {
    const name = station?.name[lang] ?? stationId;
    setWorking('publish');
    try {
      const result = await client.publish(stationId);
      notify('ok', t('publish.done', { name }), t(result.publication.upstream_stale ? 'publish.doneStale' : 'publish.doneLive'));
    } catch (error) {
      notify('danger', t('publish.failed', { name }), error instanceof Error ? error.message : undefined);
    } finally {
      setWorking(null);
      refresh();
    }
  };

  if (detail.error && !detail.data) {
    return (
      <>
        <Link href="/" className="link">
          ← {t('nav.rollouts')}
        </Link>
        <p role="alert">
          <Status tone="danger">
            {detail.error.status === 404 ? t('station.unknown', { id: stationId }) : t('station.loadFailed', { message: detail.error.message })}
          </Status>
        </p>
      </>
    );
  }

  const publication = detail.data?.publication ?? null;
  const pkg = station?.package ?? null;
  const used = points.filter((point) => point.enabled).length;
  const others = stations.data?.stations ?? [];
  const nextVersion = String((saved?.version ?? 0) + 1);
  const unpublished =
    saved !== null && pkg !== null && (publication === null || publication.alignment_version !== saved.version || publication.package_sha256 !== pkg.sha256);
  const gateFailed = report !== null && !report.passes_gate;

  return (
    <>
      <header className="page__head page__head--station">
        <Link href="/" className="link">
          ← {t('nav.rollouts')}
        </Link>
        <div className="page__row">
          <h1 className="page__title">
            <span lang="ja">{station ? station.name.ja : ' '}</span>
            {station && <small lang="en">{station.name.en}</small>}
          </h1>
          <div className="page__actions">
            {others.length > 1 && (
              <label className="field field--inline">
                <span className="label">{t('col.station')}</span>
                <select className="input" value={stationId} onChange={(event) => router.push(`/stations/${event.target.value}`)}>
                  {others.map(({ station: item }) => (
                    <option key={item.id} value={item.id}>
                      {item.name.ja} · {item.name.en}
                    </option>
                  ))}
                </select>
              </label>
            )}
            <button
              type="button"
              className={`btn${unpublished && !dirty ? ' btn--primary' : ''}`}
              onClick={publish}
              disabled={working !== null || dirty || !saved || !pkg}
              data-testid="publish"
            >
              <Icon name="publish" />
              {working === 'publish' ? t('publish.busy') : dirty ? t('station.saveFirst', { version: nextVersion }) : t('publish.action')}
            </button>
          </div>
        </div>
        <p className="page__meta">
          <code>{stationId}</code>
          {pkg && <Hash value={pkg.sha256} ext=".knznav" />}
          {publication ? (
            <span>
              {t('station.published')} <Fig>{ago(publication.published_at_ms, now, lang)}</Fig> · {publication.actor}
            </span>
          ) : (
            detail.data && <span>{t('rollouts.never')}</span>
          )}
          {detail.data?.upstream.status === 'degraded' && <Status tone="warn">{t('upstream.lkg')}</Status>}
          {unpublished && !dirty && saved && publication && publication.alignment_version !== saved.version && (
            <span>{t('station.alignmentUnpublished', { version: String(saved.version) })}</span>
          )}
        </p>
      </header>

      <div className="workspace">
        <div className="workspace__main">
          <section className="section" aria-labelledby="align-title">
            <h2 className="section__title" id="align-title">
              {t('align.title')}
            </h2>
            {!loaded ? (
              <Loading rows={6} />
            ) : !report ? (
              <p className="empty">{current?.error ?? t('align.none')}</p>
            ) : (
              <>
                <ResidualPlot report={report} hot={hot} onHot={setHot} onToggle={toggle} />
                <ParamStrip report={report} total={points.length} />
              </>
            )}
            {loaded && (
              <div className="savebar">
                <p className="savebar__state">
                  {current?.error && report ? (
                    <Status tone="warn">{t('align.lastSolve', { message: current.error })}</Status>
                  ) : gateFailed ? (
                    <Status tone="danger">{t('align.gateFailed', { gate: report.gate_m.toFixed(1) })}</Status>
                  ) : saved ? (
                    <span>
                      {dirty ? t('align.unsaved', { version: String(saved.version) }) : t('align.savedAs', { version: String(saved.version) })} ·{' '}
                      <Fig>{ago(saved.saved_at_ms, now, lang)}</Fig> · {saved.saved_by}
                    </span>
                  ) : (
                    <span>{t('align.nothingSaved')}</span>
                  )}
                </p>
                <button type="button" className="btn" onClick={reset} disabled={!dirty || working !== null}>
                  {t('align.reset')}
                </button>
                <button
                  type="button"
                  className={`btn${dirty && !gateFailed ? ' btn--primary' : ''}`}
                  onClick={save}
                  disabled={!dirty || working !== null || solving || gateFailed || Boolean(current?.error)}
                  data-testid="save"
                >
                  {working === 'save' ? t('align.saving') : t('align.save', { version: nextVersion })}
                </button>
              </div>
            )}
          </section>

          <section className="section" aria-labelledby="points-title">
            <div className="section__head">
              <h2 className="section__title" id="points-title">
                {t('points.title')}
              </h2>
              {loaded && points.length > 0 && (
                <span>
                  <Fig>{`${used} / ${points.length}`}</Fig> {t('points.used')}
                </span>
              )}
            </div>
            {!loaded ? (
              <Loading rows={5} />
            ) : points.length === 0 ? (
              <p className="empty">{t('points.none')}</p>
            ) : (
              <ControlPoints points={points} report={report} hot={hot} onHot={setHot} onToggle={toggle} open={open} onOpen={toggleOpen} keys={keys} />
            )}
          </section>
        </div>

        <div className="workspace__side">
          <OverrideManager stationId={stationId} assets={detail.data?.assets} now={now} armed={armed} onArm={setArmed} />
          <RiderSummary stationId={stationId} now={now} />
        </div>
      </div>

      <section className="section" aria-labelledby="snap-title">
        <div className="section__head">
          <h2 className="section__title" id="snap-title">
            {t('snap.title')}
          </h2>
          <span className="quiet">{t('snap.rule')}</span>
        </div>
        {!loaded ? <Loading rows={3} /> : <SnapAudit rows={alignment.data?.snap_audit ?? []} published={publication !== null} />}
      </section>

      <KeyLegend
        items={[
          { keys: ['j', 'k'], label: t('keys.move') },
          { keys: ['Enter'], label: t('keys.coordinates') },
          { keys: ['Esc'], label: t('keys.cancel') },
        ]}
      />
    </>
  );
}

/** The solved transform in one ruled row, led by the figure the publish gate is about. */
function ParamStrip({ report, total }: { report: AlignmentReport; total: number }) {
  const { t } = useLocale();
  const { params } = report;
  const ppm = (params.scale - 1) * 1e6;
  return (
    <dl className="params" data-pass={report.passes_gate}>
      <div className="params__lead">
        <dt className="label">{t('param.rms')}</dt>
        <dd data-testid="rms">
          <Fig>{metres(report.rms_m)}</Fig>
        </dd>
        <dd className="params__gate">
          <Status tone={report.passes_gate ? 'ok' : 'danger'}>
            {t(report.passes_gate ? 'param.pass' : 'param.fail')} · {t('rollouts.gate')} <Fig>{`${report.gate_m.toFixed(1)} m`}</Fig>
          </Status>
        </dd>
      </div>
      <div>
        <dt className="label">{t('param.max')}</dt>
        <dd>
          <Fig>{metres(report.max_residual_m)}</Fig>
        </dd>
      </div>
      <div>
        <dt className="label">{t('param.n')}</dt>
        <dd>
          <Fig>{`${report.used_points} / ${total}`}</Fig>
        </dd>
      </div>
      <div>
        <dt className="label">{t('param.tx')}</dt>
        <dd>
          <Fig>{`${signed(params.tx_m)} m`}</Fig>
        </dd>
      </div>
      <div>
        <dt className="label">{t('param.ty')}</dt>
        <dd>
          <Fig>{`${signed(params.ty_m)} m`}</Fig>
        </dd>
      </div>
      <div>
        <dt className="label">{t('param.scale')}</dt>
        <dd>
          <Fig>{`${signed(ppm, 0)} ppm`}</Fig>
        </dd>
      </div>
      <div>
        <dt className="label">{t('param.rotation')}</dt>
        <dd>
          <Fig>{`${signed(report.rotation_deg, 4)}°`}</Fig>
        </dd>
      </div>
    </dl>
  );
}

function ControlPoints({
  points,
  report,
  hot,
  onHot,
  onToggle,
  open,
  onOpen,
  keys,
}: {
  points: ControlPoint[];
  report: AlignmentReport | null;
  hot: string | null;
  onHot: (id: string | null) => void;
  onToggle: (id: string) => void;
  open: ReadonlySet<string>;
  onOpen: (id: string) => void;
  keys: ReturnType<typeof useRowKeys>;
}) {
  const { t } = useLocale();
  const residuals = new Map(report?.points.map((point) => [point.id, point.residual]));
  const gate = report?.gate_m ?? 1;
  return (
    <table className="table table--points">
      <thead>
        <tr>
          <th>{t('points.use')}</th>
          <th>{t('points.point')}</th>
          <th className="num">ΔE</th>
          <th className="num">ΔN</th>
          <th className="num">|r|</th>
          <th>
            <span className="visually-hidden">{t('points.coordinates')}</span>
          </th>
        </tr>
      </thead>
      <tbody ref={keys.rows} onMouseLeave={() => onHot(null)}>
        {points.map((point, index) => {
          const residual = residuals.get(point.id);
          const over = point.enabled && residual !== undefined && residual.norm_m >= gate;
          const expanded = open.has(point.id);
          return (
            <Fragment key={point.id}>
              <tr
                data-keyrow={index}
                data-cursor={keys.cursor === index || undefined}
                data-hot={hot === point.id || undefined}
                data-off={!point.enabled || undefined}
                data-open={expanded || undefined}
                onMouseEnter={() => onHot(point.id)}
              >
                <td>
                  <button
                    type="button"
                    className="switch"
                    role="switch"
                    aria-checked={point.enabled}
                    aria-label={t('points.useLabel', { id: point.id })}
                    onClick={() => onToggle(point.id)}
                  />
                </td>
                <td className="wrap">
                  <code>{point.id}</code> {point.label ?? '—'}
                </td>
                <td className="num">{residual ? <Fig>{signed(residual.east_m)}</Fig> : '—'}</td>
                <td className="num">{residual ? <Fig>{signed(residual.north_m)}</Fig> : '—'}</td>
                <td className="num">
                  {!residual ? (
                    '—'
                  ) : over ? (
                    <Status tone="danger">
                      <Fig>{metres(residual.norm_m)}</Fig>
                    </Status>
                  ) : (
                    <Fig>{metres(residual.norm_m)}</Fig>
                  )}
                </td>
                <td>
                  <button
                    type="button"
                    className="caret"
                    aria-expanded={expanded}
                    aria-label={t('points.coordinatesOf', { id: point.id })}
                    onClick={() => onOpen(point.id)}
                  />
                </td>
              </tr>
              {expanded && (
                <tr className="row-detail">
                  <td />
                  <td colSpan={5}>
                    <dl className="facts facts--pair">
                      <dt>{t('points.source')}</dt>
                      <dd>
                        x <Fig>{point.source_x.toFixed(2)}</Fig> · y <Fig>{point.source_y.toFixed(2)}</Fig>
                      </dd>
                      <dt>{t('points.target')}</dt>
                      <dd>
                        <Fig>{`${point.target_lon.toFixed(7)}°`}</Fig> E · <Fig>{`${point.target_lat.toFixed(7)}°`}</Fig> N
                      </dd>
                    </dl>
                  </td>
                </tr>
              )}
            </Fragment>
          );
        })}
      </tbody>
    </table>
  );
}

const OUTCOMES: Record<SnapOutcome, { label: StringKey; tone: Tone }> = {
  snapped: { label: 'snap.snapped', tone: 'ok' },
  no_target_in_reach: { label: 'snap.noTarget', tone: 'warn' },
  floor_unresolved: { label: 'snap.floorUnresolved', tone: 'danger' },
  unplaced: { label: 'snap.unplaced', tone: 'danger' },
  helmert: { label: 'snap.helmert', tone: 'off' },
  external: { label: 'snap.external', tone: 'off' },
};

const FARE_SIDES: Record<string, StringKey> = {
  '0': 'fare.unpaid',
  '1': 'fare.paid',
  '2': 'fare.operator',
  '3': 'fare.operator',
  '9': 'fare.gate',
};

/** How each low-precision legacy record was placed in the last publish. */
function SnapAudit({ rows, published }: { rows: SnapAuditRow[]; published: boolean }) {
  const { t } = useLocale();
  if (rows.length === 0) return <p className="empty">{t(published ? 'snap.allHelmert' : 'snap.unpublished')}</p>;
  return (
    <table className="table table--snap">
      <thead>
        <tr>
          <th>{t('snap.entity')}</th>
          <th>{t('snap.name')}</th>
          <th>{t('snap.floor')}</th>
          <th>{t('snap.fare')}</th>
          <th className="num">±m</th>
          <th>{t('snap.outcome')}</th>
          <th>{t('snap.target')}</th>
          <th className="num">Δm</th>
        </tr>
      </thead>
      <tbody>
        {rows.map((row) => {
          const outcome = OUTCOMES[row.outcome];
          return (
            <tr key={row.entity_id}>
              <td>
                <code>{row.entity_id}</code>
              </td>
              <td className="wrap">{row.name}</td>
              <td>
                <code>{row.floor_code || '—'}</code> → {row.level_id ? <code>{row.level_id}</code> : <span className="quiet">{t('snap.noLevel')}</span>}
              </td>
              <td>{row.rflag === null ? '—' : t(FARE_SIDES[String(row.rflag)] ?? 'fare.unknown')}</td>
              <td className="num">{row.precision_m === null ? '—' : <Fig>{row.precision_m}</Fig>}</td>
              <td>
                <Status tone={outcome.tone}>{t(outcome.label)}</Status>
              </td>
              <td>{row.target_id ? <code>{row.target_id}</code> : '—'}</td>
              <td className="num">{row.distance_m === null ? '—' : <Fig>{row.distance_m.toFixed(2)}</Fig>}</td>
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}
