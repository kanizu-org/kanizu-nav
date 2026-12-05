'use client';

import Link from 'next/link';
import { useEffect, useMemo, useState, type ReactNode } from 'react';

import { verifyCatalog, type VerifyOutcome } from '@/lib/catalog-verify';
import { ago, bytes, stamp } from '@/lib/format';
import { GatewayError } from '@/lib/gateway';
import { RMS_GATE_M } from '@/lib/helmert';
import type { StationRollout, UpstreamFault } from '@/lib/types';

import { AuditEvent } from './audit-event';
import { useConsole, useNow, usePolled } from './shell';
import { Badge, CardSkeleton, Dot, Hash, Icon, Segmented, type Tone } from './ui';

const DRILLS: readonly { value: UpstreamFault; label: string }[] = [
  { value: 'none', label: 'Healthy' },
  { value: 'unavailable', label: 'HTTP 503' },
  { value: 'hang', label: 'Timeout' },
];

const VERIFY_FAILURES: Record<Exclude<VerifyOutcome, { ok: true }>['reason'], string> = {
  malformed: 'catalog is malformed',
  unsupported_algorithm: 'unknown signature algorithm',
  unknown_key: 'signed by an untrusted key',
  bad_signature: 'signature does not match',
  unsupported_browser: 'this browser has no Ed25519',
};

/** `station_id → package sha256`, as the signed catalog lists them. */
function catalogPackages(text: string | undefined): Map<string, string> {
  const packages = new Map<string, string>();
  if (!text) return packages;
  try {
    const stations = (JSON.parse(text) as { catalog?: { stations?: { station_id: string; package?: { sha256?: string } }[] } }).catalog?.stations ?? [];
    for (const station of stations) packages.set(station.station_id, station.package?.sha256 ?? '');
  } catch {
    // An unparseable catalog lists nothing; the signature card says why.
  }
  return packages;
}

export function Rollouts() {
  const { client, session, refresh, notify } = useConsole();
  const now = useNow();
  const stations = usePolled('stations', (gateway) => gateway.stations());
  const catalog = usePolled('catalog', (gateway) => gateway.catalog());
  const drill = usePolled('drill', (gateway) => gateway.drill(), 10_000);
  const recent = usePolled('audit:recent', (gateway) => gateway.audit({ limit: 5 }));
  const [publishing, setPublishing] = useState<string | null>(null);
  const [drilling, setDrilling] = useState(false);

  // The same check a client app runs: canonicalise, then verify against the pinned key.
  const catalogText = catalog.data?.text;
  const [verified, setVerified] = useState<{ text: string; outcome: VerifyOutcome } | null>(null);
  useEffect(() => {
    if (!catalogText) return;
    let cancelled = false;
    void verifyCatalog(catalogText, session.signing_key.public_key).then((outcome) => {
      if (!cancelled) setVerified({ text: catalogText, outcome });
    });
    return () => {
      cancelled = true;
    };
  }, [catalogText, session.signing_key.public_key]);
  const browserCheck = verified && verified.text === catalogText ? verified.outcome : null;
  const signedPackages = useMemo(() => catalogPackages(catalogText), [catalogText]);

  const rollouts = stations.data?.stations ?? [];
  const status = stations.data?.catalog;
  const degraded = rollouts.filter((rollout) => rollout.upstream.status === 'degraded');

  const publish = async (rollout: StationRollout) => {
    setPublishing(rollout.station.id);
    try {
      const report = await client.publish(rollout.station.id);
      const stale = report.publication.upstream_stale;
      notify(
        'ok',
        `${rollout.station.name.en} published`,
        stale
          ? 'Upstream is degraded: published from last-known-good data. The catalog was re-signed.'
          : 'Directory and overlay rebuilt; the catalog was re-signed.',
      );
    } catch (error) {
      notify('danger', `${rollout.station.name.en} was not published`, error instanceof GatewayError ? error.message : 'The request failed.');
    } finally {
      setPublishing(null);
      refresh();
    }
  };

  const setDrill = async (fault: UpstreamFault) => {
    setDrilling(true);
    try {
      await client.setDrill(fault);
      notify(
        'ok',
        fault === 'none' ? 'Mock upstream restored' : 'Mock upstream is now failing',
        fault === 'none' ? 'The gateway fetched fresh data.' : 'The gateway keeps serving its last-known-good artifacts.',
      );
    } catch (error) {
      notify('danger', 'The drill could not be changed', error instanceof GatewayError ? error.message : undefined);
    } finally {
      setDrilling(false);
      refresh();
    }
  };

  return (
    <>
      <header className="page__head">
        <div>
          <h1 className="page__title">Station rollouts</h1>
          <p className="page__meta">What the CDN serves right now: one signed catalog, and per station an immutable package, a directory and a live overlay.</p>
        </div>
      </header>

      {degraded.length > 0 && <FailoverBanner degraded={degraded} total={rollouts.length} now={now} />}

      <div className="summary">
        <section className="card" aria-labelledby="catalog-title">
          <header className="card__head">
            <h2 className="card__title" id="catalog-title">
              <Icon name="shield" />
              Signed catalog
            </h2>
            <span className="card__hint mono">/cdn/catalog.json</span>
          </header>
          {!status ? (
            <CardSkeleton rows={4} />
          ) : (
            <div className="card__body">
              <div className="verdict">
                <span className="verdict__seal" data-tone={!status.published ? 'warn' : status.signature_valid ? 'ok' : 'danger'}>
                  <Icon name={status.published && !status.signature_valid ? 'shieldOff' : 'shield'} size={22} />
                </span>
                <div>
                  <p className="verdict__title">
                    {!status.published ? 'Nothing published yet' : status.signature_valid ? 'Signature valid' : 'Signature INVALID'}
                  </p>
                  <p className="verdict__sub">
                    {status.published
                      ? `Ed25519 over the canonical catalog · ${status.station_count} station${status.station_count === 1 ? '' : 's'}`
                      : 'Publish a station to sign the first catalog.'}
                    {status.error && ` · ${status.error}`}
                  </p>
                </div>
              </div>
              <dl className="facts">
                <dt>Key ID</dt>
                <dd className="mono">{status.key.key_id}</dd>
                <dt>ETag</dt>
                <dd>{status.etag ? <Hash value={status.etag.replaceAll('"', '')} head={16} tail={8} /> : <span className="muted">—</span>}</dd>
                <dt>Signed</dt>
                <dd>
                  {status.generated_at ? (
                    <>
                      <span className="mono">{stamp(Date.parse(status.generated_at))}</span>
                      <span className="muted">{ago(Date.parse(status.generated_at), now)}</span>
                    </>
                  ) : (
                    <span className="muted">—</span>
                  )}
                </dd>
                <dt>Cache-Control</dt>
                <dd title={catalog.data?.cacheControl ?? undefined}>
                  <span className="coord clip">{catalog.data?.cacheControl ?? '—'}</span>
                </dd>
              </dl>
              {status.published && (
                <div className="checks">
                  <Badge tone={status.signature_valid ? 'ok' : 'danger'}>
                    <Icon name={status.signature_valid ? 'check' : 'x'} size={12} />
                    Gateway self-check
                  </Badge>
                  {browserCheck === null ? (
                    <Badge>Verifying in this browser…</Badge>
                  ) : browserCheck.ok ? (
                    <Badge tone="ok">
                      <Icon name="check" size={12} />
                      Verified in this browser · WebCrypto
                    </Badge>
                  ) : (
                    <Badge tone={browserCheck.reason === 'unsupported_browser' ? 'warn' : 'danger'}>
                      <Icon name="x" size={12} />
                      Browser check: {VERIFY_FAILURES[browserCheck.reason]}
                    </Badge>
                  )}
                </div>
              )}
            </div>
          )}
        </section>

        <UpstreamCard rollouts={rollouts} loaded={Boolean(stations.data)} now={now}>
          {drill.data && (
            <div className="drill">
              <span title={`The demo gateway's in-process mock upstream has answered ${drill.data.requests} requests.`}>Failover drill · mock upstream</span>
              <Segmented label="Mock upstream behaviour" value={drill.data.fault} options={DRILLS} onChange={setDrill} disabled={drilling} />
            </div>
          )}
        </UpstreamCard>

        <section className="card" aria-labelledby="ops-title">
          <header className="card__head">
            <h2 className="card__title" id="ops-title">
              <Icon name="list" />
              Rollout state
            </h2>
          </header>
          {!stations.data ? (
            <CardSkeleton rows={4} />
          ) : (
            <RolloutState rollouts={rollouts} chainIntact={recent.data?.chain_intact ?? null} auditTotal={recent.data?.total ?? null} />
          )}
        </section>
      </div>

      <section className="card" aria-labelledby="stations-title">
        <header className="card__head">
          <h2 className="card__title" id="stations-title">
            <Icon name="pin" />
            Stations
          </h2>
          <span className="card__hint">Publishing rebuilds the directory and overlay, then re-signs the catalog.</span>
        </header>
        {stations.error && !stations.data ? (
          <p className="empty" role="alert">
            The stations could not be loaded: {stations.error.message}
          </p>
        ) : !stations.data ? (
          <CardSkeleton rows={3} />
        ) : rollouts.length === 0 ? (
          <p className="empty">No stations yet. Upload a station&apos;s .knznav package through the admin API to start a rollout.</p>
        ) : (
          <table className="table table--roomy table--stations">
            <thead>
              <tr>
                <th>Station</th>
                <th>Package · immutable</th>
                <th>Catalog</th>
                <th>Alignment RMS</th>
                <th>Upstream v0200</th>
                <th>Published</th>
                <th>Overrides</th>
                <th>
                  <span className="visually-hidden">Actions</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {rollouts.map((rollout) => (
                <StationRow
                  key={rollout.station.id}
                  rollout={rollout}
                  now={now}
                  signedSha={browserCheck?.ok ? signedPackages.get(rollout.station.id) : undefined}
                  catalogChecked={browserCheck !== null}
                  publishing={publishing === rollout.station.id}
                  onPublish={() => publish(rollout)}
                />
              ))}
            </tbody>
          </table>
        )}
      </section>

      <section className="card" style={{ marginTop: 'var(--sn-space-4)' }} aria-labelledby="recent-title">
        <header className="card__head">
          <h2 className="card__title" id="recent-title">
            <Icon name="clock" />
            Latest activity
          </h2>
          <div className="card__end">
            <Link href="/audit" className="btn btn--sm">
              Audit log
              <Icon name="arrowRight" size={14} />
            </Link>
          </div>
        </header>
        {!recent.data ? (
          <CardSkeleton rows={3} />
        ) : recent.data.entries.length === 0 ? (
          <p className="empty">Nothing has been recorded yet.</p>
        ) : (
          <ol>
            {recent.data.entries.map((entry) => (
              <AuditEvent key={entry.seq} entry={entry} now={now} />
            ))}
          </ol>
        )}
      </section>
    </>
  );
}

function FailoverBanner({ degraded, total, now }: { degraded: StationRollout[]; total: number; now: number }) {
  const lastGood = Math.max(...degraded.map((rollout) => rollout.last_known_good_at_ms ?? rollout.upstream.last_success_at_ms ?? 0));
  const codes = [...new Set(degraded.map((rollout) => rollout.upstream.last_error).filter((code): code is string => Boolean(code)))];
  return (
    <div className="banner" role="alert">
      <span className="banner__icon">
        <Icon name="alert" size={20} />
      </span>
      <div>
        <p className="banner__title">Upstream v0200 is degraded — failover is active</p>
        <p className="banner__text">
          The CDN keeps serving the last-known-good signed catalog, directories and overlays. Emergency overrides are owned by this gateway, so they still apply
          and still reach clients; only upstream train-operation banners are frozen.
        </p>
        <div className="banner__facts">
          <Badge tone="warn">
            {degraded.length} of {total} stations affected
          </Badge>
          <Badge tone="warn">last good fetch {lastGood ? ago(lastGood, now) : 'never'}</Badge>
          {codes.map((code) => (
            <Badge key={code} tone="warn">
              error <span className="mono">{code}</span>
            </Badge>
          ))}
        </div>
      </div>
    </div>
  );
}

function UpstreamCard({ rollouts, loaded, now, children }: { rollouts: StationRollout[]; loaded: boolean; now: number; children: ReactNode }) {
  const degraded = rollouts.filter((rollout) => rollout.upstream.status === 'degraded');
  const contacted = rollouts.filter((rollout) => rollout.upstream.status !== 'unknown');
  const provider = rollouts.find((rollout) => rollout.upstream_provider)?.upstream_provider ?? 'v0200';
  const latest = (pick: (rollout: StationRollout) => number | null) =>
    rollouts.reduce<number | null>((best, rollout) => Math.max(best ?? 0, pick(rollout) ?? 0) || null, null);
  const failures = Math.max(0, ...rollouts.map((rollout) => rollout.upstream.consecutive_failures));
  const failing = degraded[0]?.upstream;
  const tone: Tone = degraded.length > 0 ? 'warn' : contacted.length > 0 ? 'ok' : 'neutral';
  return (
    <section className="card" aria-labelledby="upstream-title">
      <header className="card__head">
        <h2 className="card__title" id="upstream-title">
          <Icon name="signal" />
          Upstream health
        </h2>
        <span className="card__hint">
          provider <span className="mono">{provider}</span>
        </span>
      </header>
      {!loaded ? (
        <CardSkeleton rows={4} />
      ) : (
        <div className="card__body">
          <div className="verdict">
            <span className="verdict__seal" data-tone={tone === 'neutral' ? 'warn' : tone}>
              <Icon name={degraded.length > 0 ? 'alert' : 'signal'} size={22} />
            </span>
            <div>
              <p className="verdict__title">{degraded.length > 0 ? 'Degraded' : contacted.length > 0 ? 'Healthy' : 'Not contacted yet'}</p>
              <p className="verdict__sub">
                {degraded.length > 0 ? 'Serving last-known-good data' : contacted.length > 0 ? 'Serving live upstream data' : 'No station has been fetched'}
              </p>
            </div>
          </div>
          <dl className="facts">
            <dt>Last success</dt>
            <dd>
              {ago(
                latest((rollout) => rollout.upstream.last_success_at_ms),
                now,
              )}
            </dd>
            <dt>Last attempt</dt>
            <dd>
              {ago(
                latest((rollout) => rollout.upstream.last_attempt_at_ms),
                now,
              )}
            </dd>
            <dt>Failures in a row</dt>
            <dd className="mono">{failures}</dd>
            <dt>Last error</dt>
            <dd title={failing?.last_error_message ?? undefined}>
              {failing?.last_error ? (
                <>
                  <span className="mono">{failing.last_error}</span>
                  <span className="muted">{failing.last_error_message}</span>
                </>
              ) : (
                <span className="muted">none</span>
              )}
            </dd>
          </dl>
          {children}
        </div>
      )}
    </section>
  );
}

function RolloutState({ rollouts, chainIntact, auditTotal }: { rollouts: StationRollout[]; chainIntact: boolean | null; auditTotal: number | null }) {
  const published = rollouts.filter((rollout) => rollout.publication).length;
  const aligned = rollouts.filter((rollout) => rollout.alignment && rollout.alignment.rms_m < RMS_GATE_M);
  const worst = Math.max(0, ...aligned.map((rollout) => rollout.alignment?.rms_m ?? 0));
  const overrides = rollouts.reduce((sum, rollout) => sum + rollout.active_overrides, 0);
  const stale = rollouts.filter((rollout) => rollout.publication?.upstream_stale).length;
  return (
    <div className="card__body">
      <ul className="policy">
        <li>
          <span>Stations published</span>
          <span className="mono">
            {published} / {rollouts.length}
          </span>
        </li>
        <li>
          <span>Alignments under {RMS_GATE_M.toFixed(1)} m RMS</span>
          <span className="mono">
            {aligned.length} / {rollouts.length}
            {aligned.length > 0 && <span className="muted"> · worst {worst.toFixed(3)} m</span>}
          </span>
        </li>
        <li>
          <span>Active emergency overrides</span>
          {overrides > 0 ? <Badge tone="danger">{overrides} active</Badge> : <span className="mono">0</span>}
        </li>
        <li>
          <span>Directories built from stale upstream</span>
          {stale > 0 ? <Badge tone="warn">{stale}</Badge> : <span className="mono">0</span>}
        </li>
        <li>
          <span>Audit hash chain</span>
          {chainIntact === null ? (
            <span className="muted">…</span>
          ) : chainIntact ? (
            <Badge tone="ok">
              <Icon name="chain" size={12} />
              intact · {auditTotal} entries
            </Badge>
          ) : (
            <Badge tone="danger" solid>
              broken
            </Badge>
          )}
        </li>
      </ul>
    </div>
  );
}

function StationRow({
  rollout,
  now,
  signedSha,
  catalogChecked,
  publishing,
  onPublish,
}: {
  rollout: StationRollout;
  now: number;
  signedSha: string | undefined;
  catalogChecked: boolean;
  publishing: boolean;
  onPublish: () => void;
}) {
  const { station, alignment, publication, upstream } = rollout;
  const pkg = station.package;
  const passes = alignment ? alignment.rms_m < RMS_GATE_M : false;
  const inCatalog = pkg && signedSha === pkg.sha256;
  const upstreamTone: Tone = upstream.status === 'ok' ? 'ok' : upstream.status === 'degraded' ? 'warn' : 'neutral';
  const blocked = !pkg ? 'Upload a package first' : !alignment ? 'Save an alignment first' : null;
  return (
    <tr>
      <td>
        <div className="cell-stack">
          <Link href={`/stations/${station.id}`} className="cell-main">
            {station.name.ja}
            <span>{station.name.en}</span>
          </Link>
          <span className="cell-sub mono">{station.id}</span>
        </div>
      </td>
      <td>
        {pkg ? (
          <div className="cell-stack">
            <Hash value={pkg.sha256} ext=".knznav" head={10} tail={8} />
            <span className="cell-sub">
              {bytes(pkg.size_bytes)} · schema {pkg.schema_version}
            </span>
          </div>
        ) : (
          <span className="muted">No package</span>
        )}
      </td>
      <td>
        {!publication ? (
          <Badge>Not published</Badge>
        ) : !catalogChecked ? (
          <Badge>Checking…</Badge>
        ) : inCatalog ? (
          <Badge tone="ok">
            <Icon name="shield" size={12} />
            Signed
          </Badge>
        ) : signedSha ? (
          <Badge tone="warn">Package changed since publish</Badge>
        ) : (
          <Badge tone="danger">Not in a verified catalog</Badge>
        )}
      </td>
      <td>
        {alignment ? (
          <div className="cell-stack">
            <span>
              <span className="mono" style={{ fontSize: '0.875rem', fontWeight: 600, marginRight: 8 }}>
                {alignment.rms_m.toFixed(3)} m
              </span>
              <Badge tone={passes ? 'ok' : 'danger'} solid={!passes}>
                {passes ? 'Pass' : 'Fail'}
              </Badge>
            </span>
            <span className="cell-sub">
              v{alignment.version} · {alignment.control_points} pts · max {alignment.max_residual_m.toFixed(3)} m
            </span>
          </div>
        ) : (
          <Badge tone="warn">No alignment</Badge>
        )}
      </td>
      <td>
        <div className="cell-stack">
          <span style={{ display: 'inline-flex', alignItems: 'center', gap: 6 }}>
            <Dot tone={upstreamTone} />
            {upstream.status === 'ok' ? 'Live' : upstream.status === 'degraded' ? 'Last-known-good' : 'Not contacted'}
          </span>
          <span className="cell-sub">
            {upstream.status === 'degraded' ? `data from ${ago(rollout.last_known_good_at_ms, now)}` : `fetched ${ago(upstream.last_success_at_ms, now)}`}
          </span>
        </div>
      </td>
      <td>
        {publication ? (
          <div className="cell-stack">
            <span>
              {ago(publication.published_at_ms, now)} <span className="muted">by</span> <span className="mono">{publication.actor}</span>
            </span>
            <span className="cell-sub">
              {publication.facility_count} facilities · {publication.store_count} stores
              {publication.upstream_stale && ' · from last-known-good'}
            </span>
          </div>
        ) : (
          <span className="muted">Never</span>
        )}
      </td>
      <td>{rollout.active_overrides > 0 ? <Badge tone="danger">{rollout.active_overrides} active</Badge> : <span className="muted">None</span>}</td>
      <td>
        <div className="row-actions">
          <Link href={`/stations/${station.id}`} className="btn btn--sm">
            Inspect
          </Link>
          <button
            type="button"
            className="btn btn--sm btn--primary"
            onClick={onPublish}
            disabled={publishing || blocked !== null}
            title={blocked ?? 'Rebuild this station and re-sign the catalog'}
          >
            <Icon name="publish" size={14} />
            {publishing ? 'Publishing…' : 'Publish'}
          </button>
        </div>
      </td>
    </tr>
  );
}
