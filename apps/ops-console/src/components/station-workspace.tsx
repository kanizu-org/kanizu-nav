'use client';

import Link from 'next/link';
import { useRouter } from 'next/navigation';
import { useEffect, useRef, useState } from 'react';

import { ago, fareFlag, signed } from '@/lib/format';
import { GatewayError } from '@/lib/gateway';
import { MIN_CONTROL_POINTS } from '@/lib/helmert';
import type { AlignmentReport, ControlPoint, SnapAuditRow, SnapOutcome } from '@/lib/types';

import { OverlayPreview, OverrideManager } from './override-manager';
import { ResidualPlot, ResidualTarget } from './residual-plot';
import { useConsole, useNow, usePolled } from './shell';
import { Badge, CardSkeleton, Hash, Icon, Segmented, type Tone } from './ui';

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
  const router = useRouter();
  const now = useNow();
  const detail = usePolled(`station:${stationId}`, (gateway) => gateway.station(stationId));
  const stations = usePolled('stations', (gateway) => gateway.stations(), 30_000);
  const alignment = usePolled(`alignment:${stationId}`, (gateway) => gateway.alignment(stationId), 15_000);
  const [draft, setDraft] = useState<Draft | null>(null);
  const [hot, setHot] = useState<string | null>(null);
  const [working, setWorking] = useState<'save' | 'publish' | null>(null);
  const solveSeq = useRef(0);

  const saved = alignment.data?.saved ?? null;
  const base = `${stationId}:${saved?.version ?? 0}`;
  const loaded = alignment.data !== undefined;
  useEffect(() => {
    if (!alignment.data) return;
    solveSeq.current += 1;
    setDraft({ base, points: alignment.data.saved?.control_points ?? [], report: alignment.data.report, error: null });
    // A new saved version (or another station) restarts the draft; a routine refetch does not.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [base, loaded]);

  const current = draft?.base === base ? draft : null;
  const points = current?.points ?? [];
  const report = current?.report ?? null;
  const dirty = current !== null && saved !== null && enabledSet(points) !== enabledSet(saved.control_points);

  const solve = (next: ControlPoint[]) => {
    const seq = ++solveSeq.current;
    setDraft((previous) => (previous ? { ...previous, points: next } : previous));
    client.testAlignment(stationId, next).then(
      (solved) => {
        if (seq === solveSeq.current) setDraft((previous) => (previous ? { ...previous, report: solved, error: null } : previous));
      },
      (error: unknown) => {
        if (seq === solveSeq.current)
          setDraft((previous) => (previous ? { ...previous, error: error instanceof Error ? error.message : 'The solve failed.' } : previous));
      },
    );
  };
  const toggle = (id: string) => solve(points.map((point) => (point.id === id ? { ...point, enabled: !point.enabled } : point)));
  const reset = () => {
    if (!alignment.data) return;
    solveSeq.current += 1;
    setDraft({ base, points: saved?.control_points ?? [], report: alignment.data.report, error: null });
  };

  const save = async () => {
    setWorking('save');
    try {
      const result = await client.saveAlignment(stationId, points);
      notify(
        'ok',
        `Alignment v${result.saved.version} saved`,
        `RMS ${result.report.rms_m.toFixed(3)} m over ${result.report.used_points} control points. Publish to put it on the CDN.`,
      );
    } catch (error) {
      const refused = error instanceof GatewayError && error.code === 'alignment_gate_failed';
      notify('danger', refused ? 'The gateway refused this alignment' : 'The alignment was not saved', error instanceof Error ? error.message : undefined);
    } finally {
      setWorking(null);
      refresh();
    }
  };

  const publish = async () => {
    setWorking('publish');
    try {
      const result = await client.publish(stationId);
      notify(
        'ok',
        'Published',
        result.publication.upstream_stale
          ? 'Upstream is degraded: built from last-known-good data. The catalog was re-signed.'
          : 'Directory and overlay rebuilt; the catalog was re-signed.',
      );
    } catch (error) {
      notify('danger', 'Not published', error instanceof Error ? error.message : undefined);
    } finally {
      setWorking(null);
      refresh();
    }
  };

  if (detail.error && !detail.data) {
    return (
      <>
        <Link href="/" className="crumb">
          <Icon name="chevronLeft" size={14} />
          Rollouts
        </Link>
        <p className="note note--danger" role="alert">
          <Icon name="alert" />
          {detail.error.status === 404 ? `There is no station “${stationId}”.` : `This station could not be loaded: ${detail.error.message}`}
        </p>
      </>
    );
  }

  const station = detail.data?.station;
  const publication = detail.data?.publication ?? null;
  const used = points.filter((point) => point.enabled).length;
  const switcher = (stations.data?.stations ?? []).map(({ station: item }) => ({ value: item.id, label: item.name.en }));
  const unpublishedAlignment = saved !== null && publication !== null && publication.alignment_version !== saved.version;

  return (
    <>
      <header className="page__head">
        <Link href="/" className="btn btn--sm" aria-label="Back to rollouts" style={{ marginBottom: 2 }}>
          <Icon name="chevronLeft" size={15} />
        </Link>
        <h1 className="page__title">
          {station ? station.name.ja : ' '}
          {station && <small>{station.name.en}</small>}
        </h1>
        <div className="page__meta" style={{ marginBottom: 4 }}>
          <span className="mono">{stationId}</span>
          {station?.package && <Hash value={station.package.sha256} ext=".knznav" head={10} tail={6} />}
          {publication && (
            <span>
              published {ago(publication.published_at_ms, now)}
              {publication.upstream_stale && ' from last-known-good upstream data'}
            </span>
          )}
          {detail.data?.upstream.status === 'degraded' && <Badge tone="warn">Upstream degraded</Badge>}
          {unpublishedAlignment && <Badge tone="info">Alignment v{saved.version} not published yet</Badge>}
        </div>
        <div className="page__actions">
          {switcher.length > 1 && <Segmented label="Station" value={stationId} options={switcher} onChange={(id) => router.push(`/stations/${id}`)} />}
          <button
            type="button"
            className="btn btn--primary"
            onClick={publish}
            disabled={working !== null || !saved || !station?.package}
            title={!saved ? 'Save an alignment first' : 'Rebuild this station and re-sign the catalog'}
          >
            <Icon name="publish" size={15} />
            {working === 'publish' ? 'Publishing…' : 'Publish'}
          </button>
        </div>
      </header>

      <div className="workspace">
        <section className="card" aria-labelledby="helmert-title">
          <header className="card__head">
            <h2 className="card__title" id="helmert-title">
              <Icon name="target" />
              2D Helmert alignment
            </h2>
            <div className="card__end">{report && <GateBadge report={report} />}</div>
          </header>
          {!loaded ? (
            <CardSkeleton rows={6} />
          ) : !report ? (
            <p className="empty">{current?.error ?? 'No alignment has been saved for this station yet. Add control points through the admin API.'}</p>
          ) : (
            <>
              <ResidualPlot report={report} hot={hot} onHot={setHot} onToggle={toggle} />
              <Solve report={report} hot={hot} onHot={setHot} />
            </>
          )}
          {loaded && current?.error && report && (
            <p className="note note--warn" style={{ margin: 'var(--sn-space-3) var(--sn-space-4) 0' }} role="alert">
              <Icon name="alert" />
              {current.error} Showing the last solve.
            </p>
          )}
          {loaded && (
            <footer className="card__foot">
              <span>
                {saved ? (
                  <>
                    {dirty ? 'Unsaved changes to' : 'Saved'} <span className="mono">v{saved.version}</span> · {ago(saved.saved_at_ms, now)} by{' '}
                    <span className="mono">{saved.saved_by}</span>
                  </>
                ) : (
                  'Nothing saved yet'
                )}
              </span>
              <button type="button" className="btn btn--sm" onClick={reset} disabled={!dirty || working !== null}>
                Reset
              </button>
              <button
                type="button"
                className="btn btn--sm btn--primary"
                onClick={save}
                disabled={!dirty || working !== null || !report?.passes_gate || Boolean(current?.error)}
                title={report && !report.passes_gate ? `RMS is not under ${report.gate_m} m: the gateway refuses to save or publish this alignment` : undefined}
              >
                {working === 'save' ? 'Saving…' : report && !report.passes_gate ? 'Gate failed' : 'Save'}
              </button>
            </footer>
          )}
        </section>

        <div className="stack">
          <section className="card" aria-labelledby="points-title">
            <header className="card__head">
              <h2 className="card__title" id="points-title">
                <Icon name="pin" />
                Control points
              </h2>
              <span className="card__hint" title={`Zero-PROJ pipeline, closed forms only. A solve needs at least ${MIN_CONTROL_POINTS} points.`}>
                {used} of {points.length} used · EPSG:3857 → WGS84 → ECEF → ENU
              </span>
            </header>
            {!loaded ? (
              <CardSkeleton rows={5} />
            ) : points.length === 0 ? (
              <p className="empty">No control points.</p>
            ) : (
              <ControlPoints points={points} report={report} hot={hot} onHot={setHot} onToggle={toggle} />
            )}
          </section>

          <section className="card" aria-labelledby="snap-title">
            <header className="card__head">
              <h2 className="card__title" id="snap-title">
                <Icon name="layers" />
                rflag snap audit
              </h2>
              <span
                className="card__hint"
                title="Low-precision legacy records snap to the nearest canonical unit or node on the same floor and the same fare side. A snap never crosses floors."
              >
                same floor, same fare side — never across
              </span>
            </header>
            {!loaded ? <CardSkeleton rows={3} /> : <SnapAudit rows={alignment.data?.snap_audit ?? []} published={publication !== null} />}
          </section>
        </div>

        <div className="stack">
          <OverrideManager stationId={stationId} assets={detail.data?.assets} now={now} />
          <OverlayPreview stationId={stationId} now={now} />
        </div>
      </div>
    </>
  );
}

function GateBadge({ report }: { report: AlignmentReport }) {
  return (
    <Badge tone={report.passes_gate ? 'ok' : 'danger'} solid large>
      <Icon name={report.passes_gate ? 'check' : 'x'} size={14} />
      {report.passes_gate ? 'Pass' : 'Fail'} · RMS {report.passes_gate ? '<' : '≥'} {report.gate_m.toFixed(1)} m
    </Badge>
  );
}

function Solve({ report, hot, onHot }: { report: AlignmentReport; hot: string | null; onHot: (id: string | null) => void }) {
  const { params } = report;
  const ppm = (params.scale - 1) * 1e6;
  // The meter runs to twice the gate, so the gate sits at its middle.
  const fill = Math.min(100, (report.rms_m / (2 * report.gate_m)) * 100);
  return (
    <div className="solve">
      <div className="gate" data-pass={report.passes_gate}>
        <span className="micro">RMS residual</span>
        <p className="gate__rms" data-testid="rms">
          {report.rms_m.toFixed(3)}
          <small>m</small>
        </p>
        <div>
          <div
            className="meter"
            role="meter"
            aria-valuemin={0}
            aria-valuemax={2 * report.gate_m}
            aria-valuenow={Number(report.rms_m.toFixed(3))}
            aria-label="RMS residual against the publish gate"
          >
            <div className="meter__fill" style={{ width: `${fill}%` }} />
            <div className="meter__tick" />
          </div>
          <div className="meter__scale">
            <span>0</span>
            <span>gate {report.gate_m.toFixed(1)} m</span>
            <span>{(2 * report.gate_m).toFixed(1)}</span>
          </div>
        </div>
        <span className="muted mono">
          max {report.max_residual_m.toFixed(3)} m · n={report.used_points}
        </span>
      </div>
      <ResidualTarget report={report} hot={hot} onHot={onHot} />
      <dl className="params">
        <div className="param" title="Translation east, metres">
          <dt>tx</dt>
          <dd className="param__value">{signed(params.tx_m)} m</dd>
        </div>
        <div className="param" title="Translation north, metres">
          <dt>ty</dt>
          <dd className="param__value">{signed(params.ty_m)} m</dd>
        </div>
        <div className="param" title={`${signed(ppm, 0)} ppm`}>
          <dt>scale</dt>
          <dd className="param__value">{params.scale.toFixed(6)}</dd>
        </div>
        <div className="param" title={`${params.rotation_rad.toFixed(6)} rad, counter-clockwise`}>
          <dt>rotation_deg</dt>
          <dd className="param__value">{signed(report.rotation_deg, 4)}°</dd>
        </div>
      </dl>
    </div>
  );
}

function ControlPoints({
  points,
  report,
  hot,
  onHot,
  onToggle,
}: {
  points: ControlPoint[];
  report: AlignmentReport | null;
  hot: string | null;
  onHot: (id: string | null) => void;
  onToggle: (id: string) => void;
}) {
  const residuals = new Map(report?.points.map((point) => [point.id, point.residual]));
  const gate = report?.gate_m ?? 1;
  return (
    <table className="table table--points">
      <thead>
        <tr>
          <th>
            <span className="visually-hidden">Used</span>
          </th>
          <th className="grow">Point</th>
          <th className="num" title="The upstream drawing's coordinate, EPSG:3857 metres (x over y)">
            EPSG:3857
          </th>
          <th className="num" title="The package's canonical coordinate, WGS84 degrees (longitude over latitude)">
            WGS84
          </th>
          <th className="num">Residual</th>
        </tr>
      </thead>
      <tbody onMouseLeave={() => onHot(null)}>
        {points.map((point) => {
          const residual = residuals.get(point.id);
          return (
            <tr key={point.id} data-hot={hot === point.id} data-off={!point.enabled} onMouseEnter={() => onHot(point.id)}>
              <td>
                <button
                  type="button"
                  className="switch"
                  role="switch"
                  aria-checked={point.enabled}
                  aria-label={`Use ${point.id} in the solve`}
                  onClick={() => onToggle(point.id)}
                />
              </td>
              <td className="grow">
                <div className="cell-stack">
                  <span className="mono" style={{ fontWeight: 600 }}>
                    {point.id}
                  </span>
                  <span className="cell-sub" title={point.label ?? undefined}>
                    {point.label ?? '—'}
                  </span>
                </div>
              </td>
              <td className="num coord">
                {point.source_x.toFixed(2)}
                <br />
                {point.source_y.toFixed(2)}
              </td>
              <td className="num coord">
                {point.target_lon.toFixed(7)}
                <br />
                {point.target_lat.toFixed(7)}
              </td>
              <td className="num">
                {residual ? (
                  <>
                    <span style={{ fontWeight: 600, color: point.enabled && residual.norm_m >= gate ? 'var(--sn-color-danger)' : undefined }}>
                      {residual.norm_m.toFixed(3)} m
                    </span>
                    <span className="resbar" data-over={residual.norm_m >= gate} aria-hidden="true">
                      <i style={{ width: `${Math.min(100, (residual.norm_m / gate) * 100)}%` }} />
                    </span>
                    <br />
                    <span className="coord">
                      E {signed(residual.east_m)} N {signed(residual.north_m)}
                    </span>
                  </>
                ) : (
                  '—'
                )}
              </td>
            </tr>
          );
        })}
      </tbody>
    </table>
  );
}

const OUTCOMES: Record<SnapOutcome, { label: string; tone: Tone }> = {
  snapped: { label: 'Snapped', tone: 'ok' },
  no_target_in_reach: { label: 'Nothing in reach', tone: 'warn' },
  floor_unresolved: { label: 'Floor unresolved', tone: 'danger' },
  unplaced: { label: 'No coordinate', tone: 'danger' },
  helmert: { label: 'Helmert only', tone: 'neutral' },
  external: { label: 'Outside station', tone: 'neutral' },
};

function SnapAudit({ rows, published }: { rows: SnapAuditRow[]; published: boolean }) {
  if (rows.length === 0) {
    return (
      <p className="empty">
        {published
          ? 'Every record in the last publish was placed by the Helmert transform alone.'
          : 'Publish the station to see how its legacy records were placed.'}
      </p>
    );
  }
  return (
    <ul className="snaps">
      {rows.map((row) => {
        const outcome = OUTCOMES[row.outcome];
        return (
          <li key={row.entity_id} className="snap">
            <div className="cell-stack">
              <span>
                <span className="mono" style={{ fontWeight: 600 }}>
                  {row.entity_id}
                </span>{' '}
                {row.name}
              </span>
              <span className="cell-sub">
                floor <span className="mono">{row.floor_code || '—'}</span> → <span className="mono">{row.level_id ?? 'no level'}</span> · rflag{' '}
                <span className="mono">{row.rflag ?? '—'}</span> {fareFlag(row.rflag)}
                {row.precision_m !== null && (
                  <>
                    {' '}
                    · ±<span className="mono">{row.precision_m}</span> m
                  </>
                )}
              </span>
            </div>
            <div className="snap__end">
              <Badge tone={outcome.tone}>{outcome.label}</Badge>
              {row.target_id && (
                <span className="mono muted">
                  {row.target_id} · {row.distance_m?.toFixed(2)} m
                </span>
              )}
            </div>
          </li>
        );
      })}
    </ul>
  );
}
