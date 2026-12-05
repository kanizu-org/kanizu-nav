'use client';

import Link from 'next/link';
import { Fragment, useEffect, useMemo, useRef, useState } from 'react';

import { auditAction, auditDetails, auditSummary } from '@/lib/audit-describe';
import { clock, day, stamp } from '@/lib/format';
import type { StringKey } from '@/lib/strings';
import type { AuditEntry, AuditFilter } from '@/lib/types';

import { FactValue } from './facts';
import { useLocale } from './locale';
import { useConsole, usePolled } from './shell';
import { Fig, KeyLegend, Loading, Pill, Status } from './ui';
import { useRowKeys } from './use-row-keys';

const ACTIONS: readonly { value: string; label: StringKey }[] = [
  { value: '', label: 'audit.filter.allActions' },
  { value: 'publish', label: 'audit.filter.publish' },
  { value: 'override', label: 'audit.filter.override' },
  { value: 'alignment', label: 'audit.filter.alignment' },
  { value: 'package', label: 'audit.filter.package' },
  { value: 'station', label: 'audit.filter.station' },
];

const PAGE = 100;
const FILTER_DEBOUNCE_MS = 250;

/** `value`, once it has stopped changing for `delayMs`. */
function useDebounced<T>(value: T, delayMs: number): T {
  const [settled, setSettled] = useState(value);
  useEffect(() => {
    const timer = setTimeout(() => setSettled(value), delayMs);
    return () => clearTimeout(timer);
  }, [value, delayMs]);
  return settled;
}

export function AuditLog({ initialStation }: { initialStation: string }) {
  const { client } = useConsole();
  const { t, lang } = useLocale();
  const [station, setStation] = useState(initialStation);
  const [action, setAction] = useState('');
  const [actor, setActor] = useState('');
  const [older, setOlder] = useState<AuditEntry[]>([]);
  const [loadingOlder, setLoadingOlder] = useState(false);
  /** The gateway has no entries older than the ones shown, for this filter. */
  const [exhausted, setExhausted] = useState(false);
  const [open, setOpen] = useState<ReadonlySet<number>>(new Set());
  const [checkedAt, setCheckedAt] = useState<number | null>(null);
  const actorInput = useRef<HTMLInputElement | null>(null);

  // Typing in the operator box must not start a request per keystroke.
  const settledActor = useDebounced(actor.trim(), FILTER_DEBOUNCE_MS);
  const filter = useMemo<AuditFilter>(
    () => ({ station_id: station || undefined, action: action || undefined, actor: settledActor || undefined }),
    [station, action, settledActor],
  );
  const key = JSON.stringify(filter);
  const liveKey = useRef(key);
  liveKey.current = key;
  useEffect(() => {
    setOlder([]);
    setExhausted(false);
  }, [key]);

  const stations = usePolled('stations', (gateway) => gateway.stations(), 30_000);
  const page = usePolled(`audit:${key}`, (gateway) => gateway.audit({ ...filter, limit: PAGE }));
  useEffect(() => {
    if (page.data) setCheckedAt(Date.now());
  }, [page.data]);

  const entries = useMemo(() => {
    const newest = page.data?.entries ?? [];
    const oldestSeq = newest.at(-1)?.seq ?? Infinity;
    return [...newest, ...older.filter((entry) => entry.seq < oldestSeq)];
  }, [page.data, older]);

  const toggle = (seq: number) =>
    setOpen((previous) => {
      const next = new Set(previous);
      if (!next.delete(seq)) next.add(seq);
      return next;
    });
  const keys = useRowKeys({
    count: entries.length,
    onEnter: (index) => entries[index] && toggle(entries[index].seq),
    onEscape: () => setOpen(new Set()),
    filter: actorInput,
  });

  const oldest = entries.at(-1);
  const mayHaveOlder = oldest !== undefined && oldest.seq > 1 && !exhausted && (page.data?.entries.length === PAGE || older.length > 0);
  const loadOlder = async () => {
    if (!oldest) return;
    setLoadingOlder(true);
    try {
      const next = await client.audit({ ...filter, before_seq: oldest.seq, limit: PAGE });
      if (liveKey.current !== key) return; // The filter changed while this page was on its way.
      setOlder((current) => [...current, ...next.entries]);
      if (next.entries.length < PAGE) setExhausted(true);
    } finally {
      setLoadingOlder(false);
    }
  };
  const filtered = Boolean(station || action || actor.trim());
  const names = new Map(stations.data?.stations.map(({ station: item }) => [item.id, item.name[lang]]));

  return (
    <>
      <header className="page__head page__head--split">
        <h1 className="page__title">{t('audit.title')}</h1>
        {page.data?.chain_intact && (
          <Status tone="ok" className="page__status">
            {t('chain.intact')} · <Fig>{page.data.total}</Fig> {t('audit.entries')} · {t('audit.checked')} <Fig>{checkedAt ? clock(checkedAt) : '—'}</Fig>
          </Status>
        )}
      </header>

      {page.data && !page.data.chain_intact && (
        <div className="broken" role="alert">
          <Pill tone="danger">{t('chain.brokenAt', { seq: String(page.data.first_broken_seq ?? '?') })}</Pill>
          <p>{t('chain.brokenText')}</p>
        </div>
      )}

      <div className="toolbar" role="search" aria-label={t('audit.filter.label')}>
        <label className="field">
          <span className="label">{t('col.station')}</span>
          <select className="input" value={station} onChange={(event) => setStation(event.target.value)}>
            <option value="">{t('audit.filter.allStations')}</option>
            {stations.data?.stations.map(({ station: item }) => (
              <option key={item.id} value={item.id}>
                {item.name.ja} · {item.name.en}
              </option>
            ))}
          </select>
        </label>
        <label className="field">
          <span className="label">{t('col.action')}</span>
          <select className="input" value={action} onChange={(event) => setAction(event.target.value)}>
            {ACTIONS.map((item) => (
              <option key={item.value} value={item.value}>
                {t(item.label)}
              </option>
            ))}
          </select>
        </label>
        <label className="field">
          <span className="label">{t('col.actor')}</span>
          <input
            ref={actorInput}
            className="input"
            value={actor}
            onChange={(event) => setActor(event.target.value)}
            placeholder={t('audit.filter.anyActor')}
            spellCheck={false}
            autoComplete="off"
            data-testid="actor-filter"
          />
        </label>
        <p className="toolbar__end">
          <span>
            <Fig>{filtered && page.data ? `${entries.length} / ${page.data.total}` : entries.length}</Fig> {t('audit.shown')}
          </span>
          {filtered && (
            <button
              type="button"
              className="btn"
              onClick={() => {
                setStation('');
                setAction('');
                setActor('');
              }}
            >
              {t('audit.filter.clear')}
            </button>
          )}
        </p>
      </div>

      {!page.data && !page.error && <Loading rows={4} />}
      {page.error && !page.data && (
        <p role="alert">
          <Status tone="danger">{t('audit.loadFailed', { message: page.error.message })}</Status>
        </p>
      )}
      {page.data && entries.length === 0 && <p className="empty">{t('audit.empty')}</p>}
      {entries.length > 0 && (
        <table className="table table--audit">
          <thead>
            <tr>
              <th className="num">#</th>
              <th>{t('col.time')}</th>
              <th>{t('col.action')}</th>
              <th>{t('col.station')}</th>
              <th>{t('col.actor')}</th>
              <th>{t('col.summary')}</th>
              <th>{t('col.hash')}</th>
            </tr>
          </thead>
          <tbody ref={keys.rows}>
            {entries.map((entry, index) => {
              const label = day(entry.at_ms, lang);
              const previous = entries[index - 1];
              const expanded = open.has(entry.seq);
              const described = auditAction(entry, t);
              return (
                <Fragment key={entry.seq}>
                  {(!previous || day(previous.at_ms, lang) !== label) && (
                    <tr className="row-day">
                      <th colSpan={7} scope="rowgroup">
                        {label}
                      </th>
                    </tr>
                  )}
                  <tr data-keyrow={index} data-cursor={keys.cursor === index || undefined} data-open={expanded || undefined} onClick={() => toggle(entry.seq)}>
                    <td className="num">
                      <Fig>{entry.seq}</Fig>
                    </td>
                    <td>
                      <time dateTime={new Date(entry.at_ms).toISOString()}>
                        <Fig>{clock(entry.at_ms)}</Fig>
                      </time>
                    </td>
                    <td>
                      <button type="button" className="rowbtn" aria-expanded={expanded} onClick={(event) => (event.stopPropagation(), toggle(entry.seq))}>
                        <Status tone={described.tone}>{described.label}</Status>
                      </button>
                    </td>
                    <td>
                      {entry.station_id ? (
                        <Link href={`/stations/${entry.station_id}`} className="link" onClick={(event) => event.stopPropagation()}>
                          {names.get(entry.station_id) ?? <code>{entry.station_id}</code>}
                        </Link>
                      ) : (
                        '—'
                      )}
                    </td>
                    <td>{entry.actor}</td>
                    <td className="wrap">
                      <span className="summary">
                        {auditSummary(entry, t, lang).map((fact) => (
                          <span key={fact.label}>
                            <span className="quiet">{fact.label}</span> <FactValue fact={fact} />
                          </span>
                        ))}
                      </span>
                    </td>
                    <td>
                      <code title={entry.hash}>{entry.hash.slice(0, 8)}</code>
                    </td>
                  </tr>
                  {expanded && (
                    <tr className="row-detail">
                      <td />
                      <td colSpan={6}>
                        <dl className="facts facts--pair">
                          <dt>{t('col.time')}</dt>
                          <dd>
                            <Fig>{stamp(entry.at_ms)}</Fig>
                          </dd>
                          <dt>{t('audit.field.action')}</dt>
                          <dd>
                            <code>{entry.action}</code>
                          </dd>
                          {entry.station_id && (
                            <>
                              <dt>{t('col.station')}</dt>
                              <dd>
                                <code>{entry.station_id}</code>
                              </dd>
                            </>
                          )}
                          {auditDetails(entry, t, lang).map((fact) => (
                            <Fragment key={fact.label}>
                              <dt>{fact.label}</dt>
                              <dd>
                                <FactValue fact={fact} />
                              </dd>
                            </Fragment>
                          ))}
                          <dt>{t('audit.field.hash')}</dt>
                          <dd>
                            <code>{entry.hash}</code>
                          </dd>
                          <dt>{t('audit.field.prevHash')}</dt>
                          <dd>
                            <code>{entry.prev_hash}</code>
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
      )}
      {mayHaveOlder && (
        <p className="section__foot">
          <button type="button" className="btn" onClick={loadOlder} disabled={loadingOlder}>
            {loadingOlder ? t('audit.loading') : t('audit.older')}
          </button>
        </p>
      )}

      <KeyLegend
        items={[
          { keys: ['j', 'k'], label: t('keys.move') },
          { keys: ['Enter'], label: t('keys.details') },
          { keys: ['/'], label: t('keys.filter') },
          { keys: ['Esc'], label: t('keys.close') },
        ]}
      />
    </>
  );
}
