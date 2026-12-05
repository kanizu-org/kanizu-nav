'use client';

import Link from 'next/link';
import { useRouter } from 'next/navigation';
import { Fragment, useEffect, useMemo, useState } from 'react';

import { auditAction } from '@/lib/audit-describe';
import { verifyCatalog, type VerifyOutcome } from '@/lib/catalog-verify';
import { ago, clock, metres, stamp } from '@/lib/format';
import { GatewayError } from '@/lib/gateway';
import { RMS_GATE_M } from '@/lib/helmert';
import type { StringKey } from '@/lib/strings';
import type { AuditPage, CatalogStatus, CdnDocument, DrillState, StationRollout, UpstreamFault } from '@/lib/types';

import { useLocale } from './locale';
import { useConsole, useNow, usePolled } from './shell';
import { Fig, Hash, Icon, KeyLegend, Loading, Pill, Segmented, Status, type Tone } from './ui';
import { useRowKeys } from './use-row-keys';

const VERIFY_FAILURES: Record<Exclude<VerifyOutcome, { ok: true }>['reason'], StringKey> = {
  malformed: 'catalog.fail.malformed',
  unsupported_algorithm: 'catalog.fail.algorithm',
  unknown_key: 'catalog.fail.key',
  bad_signature: 'catalog.fail.signature',
  unsupported_browser: 'catalog.fail.browser',
};

/** `station_id → package sha256`, as the signed catalog lists them. */
function catalogPackages(text: string | undefined): Map<string, string> {
  const packages = new Map<string, string>();
  if (!text) return packages;
  try {
    const stations = (JSON.parse(text) as { catalog?: { stations?: { station_id: string; package?: { sha256?: string } }[] } }).catalog?.stations ?? [];
    for (const station of stations) packages.set(station.station_id, station.package?.sha256 ?? '');
  } catch {
    // An unparseable catalog lists nothing; the catalog cell says why.
  }
  return packages;
}

/** Why a station cannot be published, as a sentence for the row beneath it. */
function blockedReason(rollout: StationRollout): { key: StringKey; vars?: Record<string, string> } | null {
  if (!rollout.station.package) return { key: 'rollouts.blocked.noPackage' };
  if (!rollout.alignment) return { key: 'rollouts.blocked.noAlignment' };
  if (rollout.alignment.rms_m >= RMS_GATE_M) {
    return { key: 'rollouts.blocked.gate', vars: { rms: rollout.alignment.rms_m.toFixed(3), gate: RMS_GATE_M.toFixed(1) } };
  }
  return null;
}

/** Whether publishing this station would change what the CDN serves. */
function hasUnpublishedChanges({ station, alignment, publication }: StationRollout): boolean {
  if (!station.package || !alignment) return false;
  return !publication || publication.alignment_version !== alignment.version || publication.package_sha256 !== station.package.sha256;
}

export function Rollouts() {
  const { client, session, refresh, notify } = useConsole();
  const { t, lang } = useLocale();
  const router = useRouter();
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
  const degraded = rollouts.filter((rollout) => rollout.upstream.status === 'degraded');
  const keys = useRowKeys({ count: rollouts.length, onEnter: (index) => rollouts[index] && router.push(`/stations/${rollouts[index].station.id}`) });

  const publish = async (rollout: StationRollout) => {
    const name = rollout.station.name[lang];
    setPublishing(rollout.station.id);
    try {
      const report = await client.publish(rollout.station.id);
      notify('ok', t('publish.done', { name }), t(report.publication.upstream_stale ? 'publish.doneStale' : 'publish.doneLive'));
    } catch (error) {
      notify('danger', t('publish.failed', { name }), error instanceof GatewayError ? error.message : undefined);
    } finally {
      setPublishing(null);
      refresh();
    }
  };

  const setDrill = async (fault: UpstreamFault) => {
    setDrilling(true);
    try {
      await client.setDrill(fault);
      notify('ok', t(fault === 'none' ? 'drill.restored' : 'drill.failing'));
    } catch (error) {
      notify('danger', t('drill.failed'), error instanceof GatewayError ? error.message : undefined);
    } finally {
      setDrilling(false);
      refresh();
    }
  };

  return (
    <>
      <header className="page__head">
        <h1 className="page__title">{t('rollouts.title')}</h1>
      </header>

      {degraded.length > 0 && <FailoverStrip degraded={degraded} total={rollouts.length} />}

      <StatusStrip
        rollouts={rollouts}
        loaded={Boolean(stations.data)}
        status={stations.data?.catalog}
        catalog={catalog.data ?? null}
        browserCheck={browserCheck}
        audit={recent.data}
        now={now}
      />

      <section className="section" aria-labelledby="stations-title">
        <h2 className="section__title" id="stations-title">
          {t('rollouts.stations')}
        </h2>
        {stations.error && !stations.data ? (
          <p role="alert">
            <Status tone="danger">{t('rollouts.loadFailed', { message: stations.error.message })}</Status>
          </p>
        ) : !stations.data ? (
          <Loading rows={3} />
        ) : rollouts.length === 0 ? (
          <p className="empty">{t('rollouts.empty')}</p>
        ) : (
          <table className="table board">
            <thead>
              <tr>
                <th>{t('col.station')}</th>
                <th>{t('col.package')}</th>
                <th className="num">{t('col.rms')}</th>
                <th>{t('col.upstream')}</th>
                <th>{t('col.overrides')}</th>
                <th>{t('col.published')}</th>
                <th>
                  <span className="visually-hidden">{t('col.actions')}</span>
                </th>
              </tr>
            </thead>
            <tbody ref={keys.rows}>
              {rollouts.map((rollout, index) => (
                <StationRow
                  key={rollout.station.id}
                  rollout={rollout}
                  now={now}
                  index={index}
                  cursor={keys.cursor === index}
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

      <section className="section" aria-labelledby="recent-title">
        <div className="section__head">
          <h2 className="section__title" id="recent-title">
            {t('rollouts.activity')}
          </h2>
          <Link href="/audit" className="link">
            {t('rollouts.viewAudit')}
          </Link>
        </div>
        {!recent.data ? (
          <Loading rows={3} />
        ) : recent.data.entries.length === 0 ? (
          <p className="empty">{t('rollouts.noActivity')}</p>
        ) : (
          <table className="table">
            <thead>
              <tr>
                <th>{t('col.time')}</th>
                <th>{t('col.action')}</th>
                <th>{t('col.station')}</th>
                <th>{t('col.actor')}</th>
              </tr>
            </thead>
            <tbody>
              {recent.data.entries.slice(0, 5).map((entry) => {
                const action = auditAction(entry, t);
                return (
                  <tr key={entry.seq}>
                    <td>
                      <time dateTime={new Date(entry.at_ms).toISOString()} title={stamp(entry.at_ms)}>
                        <Fig>{clock(entry.at_ms)}</Fig>
                      </time>
                    </td>
                    <td>
                      <Status tone={action.tone}>{action.label}</Status>
                    </td>
                    <td>{entry.station_id ? <StationName id={entry.station_id} rollouts={rollouts} /> : '—'}</td>
                    <td>{entry.actor}</td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        )}
      </section>

      {drill.data && <DrillToolbar drill={drill.data} busy={drilling} onChange={setDrill} />}

      <KeyLegend
        items={[
          { keys: ['j', 'k'], label: t('keys.move') },
          { keys: ['Enter'], label: t('keys.openStation') },
        ]}
      />
    </>
  );
}

function StationName({ id, rollouts }: { id: string; rollouts: StationRollout[] }) {
  const { lang } = useLocale();
  const station = rollouts.find((rollout) => rollout.station.id === id)?.station;
  return (
    <Link href={`/stations/${id}`} className="link">
      {station ? station.name[lang] : <code>{id}</code>}
    </Link>
  );
}

/** One line that leads the screen while the gateway serves last-known-good data. */
function FailoverStrip({ degraded, total }: { degraded: StationRollout[]; total: number }) {
  const { t } = useLocale();
  const lastGood = Math.max(...degraded.map((rollout) => rollout.last_known_good_at_ms ?? rollout.upstream.last_success_at_ms ?? 0));
  const codes = [...new Set(degraded.map((rollout) => rollout.upstream.last_error).filter((code): code is string => Boolean(code)))];
  return (
    <div className="failover" role="alert">
      <Pill tone="warn">{t('failover.pill')}</Pill>
      <p>
        {t('failover.line')} <Fig>{lastGood ? clock(lastGood) : '—'}</Fig>
        {t('failover.lineEnd')} {t('failover.overrides')}
      </p>
      <span className="failover__facts">
        <Fig>{`${degraded.length} / ${total}`}</Fig> {t('failover.stations')}
        {codes.map((code) => (
          <code key={code}>{code}</code>
        ))}
      </span>
    </div>
  );
}

function StatusStrip({
  rollouts,
  loaded,
  status,
  catalog,
  browserCheck,
  audit,
  now,
}: {
  rollouts: StationRollout[];
  loaded: boolean;
  status: CatalogStatus | undefined;
  catalog: CdnDocument | null;
  browserCheck: VerifyOutcome | null;
  audit: AuditPage | undefined;
  now: number;
}) {
  const { t, lang } = useLocale();
  const [open, setOpen] = useState(false);

  const degraded = rollouts.filter((rollout) => rollout.upstream.status === 'degraded');
  const contacted = rollouts.filter((rollout) => rollout.upstream.status !== 'unknown');
  const latest = (pick: (rollout: StationRollout) => number | null) =>
    rollouts.reduce<number | null>((best, rollout) => Math.max(best ?? 0, pick(rollout) ?? 0) || null, null);
  const lastSuccess = latest((rollout) => rollout.upstream.last_success_at_ms);
  const lastGood = latest((rollout) => rollout.last_known_good_at_ms);
  const failures = Math.max(0, ...rollouts.map((rollout) => rollout.upstream.consecutive_failures));
  const failing = degraded[0]?.upstream;

  const withOverrides = rollouts.filter((rollout) => rollout.active_overrides > 0);
  const overrides = withOverrides.reduce((sum, rollout) => sum + rollout.active_overrides, 0);

  const signedAt = status?.generated_at ? Date.parse(status.generated_at) : null;
  const catalogTone: Tone = !status?.published
    ? 'warn'
    : !status.signature_valid || (browserCheck && !browserCheck.ok && browserCheck.reason !== 'unsupported_browser')
      ? 'danger'
      : 'ok';
  const browserTone: Tone = browserCheck === null ? 'off' : browserCheck.ok ? 'ok' : browserCheck.reason === 'unsupported_browser' ? 'warn' : 'danger';
  const browserText =
    browserCheck === null
      ? t('catalog.browserChecking')
      : browserCheck.ok
        ? t('catalog.browserOk')
        : t('catalog.browserFailed', { reason: t(VERIFY_FAILURES[browserCheck.reason]) });

  return (
    <section className="strip" aria-label={t('strip.label')}>
      <div className="strip__cells">
        <div className="strip__cell">
          <h2 className="label">{t('strip.catalog')}</h2>
          {!status ? (
            <Loading rows={1} />
          ) : (
            <>
              <p className="strip__value">
                <Status tone={catalogTone}>
                  {!status.published ? (
                    t('catalog.none')
                  ) : status.signature_valid ? (
                    <>
                      {t('catalog.signed')} <Fig>{signedAt ? clock(signedAt) : '—'}</Fig>
                    </>
                  ) : (
                    t('catalog.invalid')
                  )}
                </Status>
              </p>
              <p className="strip__sub">
                {status.published && <span>{browserText}</span>}
                <button type="button" className="disclosure" aria-expanded={open} aria-controls="catalog-details" onClick={() => setOpen((value) => !value)}>
                  {t('catalog.details')}
                </button>
              </p>
            </>
          )}
        </div>

        <div className="strip__cell" data-tone={degraded.length > 0 ? 'warn' : undefined}>
          <h2 className="label">{t('strip.upstream')}</h2>
          {!loaded ? (
            <Loading rows={1} />
          ) : (
            <>
              <p className="strip__value">
                {degraded.length > 0 ? (
                  <Status tone="warn">
                    {t('upstream.lkgSince')} <Fig>{lastGood ? clock(lastGood) : '—'}</Fig>
                  </Status>
                ) : contacted.length > 0 ? (
                  <Status tone="ok">
                    {t('upstream.live')} · <Fig>{ago(lastSuccess, now, lang)}</Fig>
                  </Status>
                ) : (
                  <Status tone="off">{t('upstream.notContacted')}</Status>
                )}
              </p>
              <p className="strip__sub">
                {degraded.length > 0 ? (
                  <>
                    <span>
                      {t('upstream.failures')} <Fig>{failures}</Fig>
                    </span>
                    {failing?.last_error && <code title={failing.last_error_message ?? undefined}>{failing.last_error}</code>}
                  </>
                ) : (
                  <span>
                    {t('upstream.stationsLive')} <Fig>{`${contacted.length} / ${rollouts.length}`}</Fig>
                  </span>
                )}
              </p>
            </>
          )}
        </div>

        <div className="strip__cell">
          <h2 className="label">{t('strip.overrides')}</h2>
          {!loaded ? (
            <Loading rows={1} />
          ) : (
            <>
              <p className="strip__value">
                {overrides > 0 ? (
                  <Status tone="danger">
                    <Fig>{overrides}</Fig> {t('overrides.active')}
                  </Status>
                ) : (
                  <Status tone="ok">{t('overrides.none')}</Status>
                )}
              </p>
              <p className="strip__sub">
                {withOverrides.map((rollout) => (
                  <Link key={rollout.station.id} href={`/stations/${rollout.station.id}`} className="link">
                    {rollout.station.name[lang]}
                  </Link>
                ))}
              </p>
            </>
          )}
        </div>

        <div className="strip__cell">
          <h2 className="label">{t('strip.chain')}</h2>
          {!audit ? (
            <Loading rows={1} />
          ) : (
            <>
              <p className="strip__value">
                {audit.chain_intact ? (
                  <Status tone="ok">
                    {t('chain.intact')} · <Fig>{`#${audit.total}`}</Fig>
                  </Status>
                ) : (
                  <Pill tone="danger">{t('chain.brokenAt', { seq: String(audit.first_broken_seq ?? '?') })}</Pill>
                )}
              </p>
              <p className="strip__sub">
                <Link href="/audit" className="link">
                  {t('nav.audit')}
                </Link>
              </p>
            </>
          )}
        </div>
      </div>

      {open && status && (
        <dl className="strip__details facts" id="catalog-details">
          <dt>{t('catalog.selfCheck')}</dt>
          <dd>
            <Status tone={!status.published ? 'off' : status.signature_valid ? 'ok' : 'danger'}>
              {!status.published ? t('catalog.none') : status.signature_valid ? t('catalog.selfCheckOk') : (status.error ?? t('catalog.invalid'))}
            </Status>
          </dd>
          <dt>{t('catalog.browserCheck')}</dt>
          <dd>
            <Status tone={browserTone}>{browserText}</Status>
          </dd>
          <dt>{t('catalog.signedAt')}</dt>
          <dd>{signedAt ? <Fig>{stamp(signedAt)}</Fig> : '—'}</dd>
          <dt>{t('catalog.stations')}</dt>
          <dd>
            <Fig>{status.station_count}</Fig>
          </dd>
          <dt>{t('catalog.keyId')}</dt>
          <dd>
            <code>{status.key.key_id}</code>
          </dd>
          <dt>{t('catalog.etag')}</dt>
          <dd>{status.etag ? <Hash value={status.etag.replaceAll('"', '')} head={16} tail={8} /> : '—'}</dd>
          <dt>{t('catalog.cache')}</dt>
          <dd>
            <code>{catalog?.cacheControl ?? '—'}</code>
          </dd>
        </dl>
      )}
    </section>
  );
}

function StationRow({
  rollout,
  now,
  index,
  cursor,
  signedSha,
  catalogChecked,
  publishing,
  onPublish,
}: {
  rollout: StationRollout;
  now: number;
  index: number;
  cursor: boolean;
  signedSha: string | undefined;
  catalogChecked: boolean;
  publishing: boolean;
  onPublish: () => void;
}) {
  const { t, lang } = useLocale();
  const { station, alignment, publication, upstream } = rollout;
  const pkg = station.package;
  const passes = alignment ? alignment.rms_m < RMS_GATE_M : false;
  const blocked = blockedReason(rollout);
  const changed = hasUnpublishedChanges(rollout);
  // Only exceptions are shown: a package the verified catalog does not vouch for.
  const catalogIssue: StringKey | null =
    !pkg || !publication || !catalogChecked || signedSha === pkg.sha256 ? null : signedSha ? 'rollouts.packageChanged' : 'rollouts.notInCatalog';
  return (
    <Fragment>
      <tr data-keyrow={index} data-cursor={cursor || undefined} data-noted={blocked ? true : undefined}>
        <td>
          <Link href={`/stations/${station.id}`} className="board__station">
            <strong lang="ja">{station.name.ja}</strong>
            <span lang="en">{station.name.en}</span>
          </Link>
        </td>
        <td>
          {pkg ? (
            <span className="cell-line">
              <Hash value={pkg.sha256} />
              {catalogIssue && <Status tone={catalogIssue === 'rollouts.notInCatalog' ? 'danger' : 'warn'}>{t(catalogIssue)}</Status>}
            </span>
          ) : (
            <Status tone="warn">{t('rollouts.noPackage')}</Status>
          )}
        </td>
        <td className="num">
          {!alignment ? (
            <Status tone="warn">{t('rollouts.noAlignment')}</Status>
          ) : passes ? (
            <Fig>{metres(alignment.rms_m)}</Fig>
          ) : (
            <Status tone="danger">
              <Fig>{metres(alignment.rms_m)}</Fig> · {t('rollouts.gate')} <Fig>{RMS_GATE_M.toFixed(1)}</Fig>
            </Status>
          )}
        </td>
        <td>
          {upstream.status === 'ok' ? (
            <Status tone="ok">
              {t('upstream.live')} · <Fig>{ago(upstream.last_success_at_ms, now, lang)}</Fig>
            </Status>
          ) : upstream.status === 'degraded' ? (
            <Status tone="warn">
              {t('upstream.lkg')} · <Fig>{ago(rollout.last_known_good_at_ms, now, lang)}</Fig>
            </Status>
          ) : (
            <Status tone="off">{t('upstream.notContacted')}</Status>
          )}
        </td>
        <td>
          {rollout.active_overrides > 0 ? (
            <Status tone="danger">
              <Fig>{rollout.active_overrides}</Fig> {t('overrides.active')}
            </Status>
          ) : (
            <span className="quiet">{t('overrides.noneShort')}</span>
          )}
        </td>
        <td>
          {publication ? (
            <span className="cell-line">
              <Fig>{ago(publication.published_at_ms, now, lang)}</Fig>
              <span className="quiet">{publication.actor}</span>
              {changed && <Status tone="warn">{t('rollouts.unpublished')}</Status>}
            </span>
          ) : (
            <span className="quiet">{t('rollouts.never')}</span>
          )}
        </td>
        <td className="board__actions">
          <button type="button" className={`btn${changed ? ' btn--primary' : ''}`} onClick={onPublish} disabled={publishing || blocked !== null}>
            <Icon name="publish" />
            {publishing ? t('publish.busy') : t('publish.action')}
          </button>
        </td>
      </tr>
      {blocked && (
        <tr className="row-note">
          <td colSpan={7}>
            <Status tone="danger">
              {t('rollouts.blocked', { name: station.name[lang] })} {t(blocked.key, blocked.vars)}
            </Status>
            <Link href={`/stations/${station.id}`} className="link">
              {t('rollouts.inspect')}
            </Link>
          </td>
        </tr>
      )}
    </Fragment>
  );
}

/** Fault injection for the demo gateway's mock upstream. Kept apart from the real status above. */
function DrillToolbar({ drill, busy, onChange }: { drill: DrillState; busy: boolean; onChange: (fault: UpstreamFault) => void }) {
  const { t } = useLocale();
  const options = [
    { value: 'none', label: t('drill.none') },
    { value: 'unavailable', label: t('drill.unavailable') },
    { value: 'hang', label: t('drill.hang') },
  ] as const;
  return (
    <aside className="mock" aria-label={t('drill.label')}>
      <strong className="mock__tag">MOCK</strong>
      <span>{t('drill.label')}</span>
      <Segmented label={t('drill.label')} value={drill.fault} options={options} onChange={onChange} disabled={busy} />
      <span className="quiet">
        {t('drill.requests')} <Fig>{drill.requests}</Fig>
      </span>
    </aside>
  );
}
