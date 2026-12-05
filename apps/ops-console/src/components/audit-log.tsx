'use client';

import { useEffect, useMemo, useState } from 'react';

import { day } from '@/lib/format';
import type { AuditEntry, AuditFilter } from '@/lib/types';

import { AuditEvent } from './audit-event';
import { useConsole, useNow, usePolled } from './shell';
import { Badge, CardSkeleton, Icon } from './ui';

const ACTIONS = [
  { value: '', label: 'All actions' },
  { value: 'publish', label: 'Publishes' },
  { value: 'override', label: 'Emergency overrides' },
  { value: 'alignment', label: 'Alignments' },
  { value: 'package', label: 'Packages' },
  { value: 'station', label: 'Station settings' },
] as const;

const PAGE = 100;

export function AuditLog({ initialStation }: { initialStation: string }) {
  const { client } = useConsole();
  const now = useNow(5000);
  const [station, setStation] = useState(initialStation);
  const [action, setAction] = useState('');
  const [actor, setActor] = useState('');
  const [older, setOlder] = useState<AuditEntry[]>([]);
  const [loadingOlder, setLoadingOlder] = useState(false);

  const filter = useMemo<AuditFilter>(
    () => ({ station_id: station || undefined, action: action || undefined, actor: actor.trim() || undefined }),
    [station, action, actor],
  );
  const key = JSON.stringify(filter);
  useEffect(() => setOlder([]), [key]);

  const stations = usePolled('stations', (gateway) => gateway.stations(), 30_000);
  const page = usePolled(`audit:${key}`, (gateway) => gateway.audit({ ...filter, limit: PAGE }));

  const entries = useMemo(() => {
    const newest = page.data?.entries ?? [];
    const oldestSeq = newest.at(-1)?.seq ?? Infinity;
    return [...newest, ...older.filter((entry) => entry.seq < oldestSeq)];
  }, [page.data, older]);

  const days = useMemo(() => {
    const groups: { label: string; entries: AuditEntry[] }[] = [];
    for (const entry of entries) {
      const label = day(entry.at_ms);
      if (groups.at(-1)?.label === label) groups.at(-1)?.entries.push(entry);
      else groups.push({ label, entries: [entry] });
    }
    return groups;
  }, [entries]);

  const oldest = entries.at(-1);
  const mayHaveOlder = oldest !== undefined && oldest.seq > 1 && (page.data?.entries.length === PAGE || older.length > 0);
  const loadOlder = async () => {
    if (!oldest) return;
    setLoadingOlder(true);
    try {
      const next = await client.audit({ ...filter, before_seq: oldest.seq, limit: PAGE });
      setOlder((current) => [...current, ...next.entries]);
    } finally {
      setLoadingOlder(false);
    }
  };
  const filtered = Boolean(station || action || actor.trim());

  return (
    <>
      <header className="page__head">
        <div>
          <h1 className="page__title">Publish &amp; override audit log</h1>
          <p className="page__meta">Append-only. Every entry is hashed over the one before it, so a removed or edited entry breaks the chain.</p>
        </div>
        {page.data && (
          <div className="page__actions">
            {page.data.chain_intact ? (
              <Badge tone="ok" large>
                <Icon name="chain" size={14} />
                Hash chain intact · {page.data.total} entries
              </Badge>
            ) : (
              <Badge tone="danger" solid large>
                <Icon name="alert" size={14} />
                Chain broken at #{page.data.first_broken_seq}
              </Badge>
            )}
          </div>
        )}
      </header>

      <section className="card">
        <div className="filters">
          <label className="field">
            <span className="micro">Station</span>
            <select className="input" value={station} onChange={(event) => setStation(event.target.value)}>
              <option value="">All stations</option>
              {stations.data?.stations.map(({ station: item }) => (
                <option key={item.id} value={item.id}>
                  {item.name.en} · {item.name.ja}
                </option>
              ))}
            </select>
          </label>
          <label className="field">
            <span className="micro">Action</span>
            <select className="input" value={action} onChange={(event) => setAction(event.target.value)}>
              {ACTIONS.map((item) => (
                <option key={item.value} value={item.value}>
                  {item.label}
                </option>
              ))}
            </select>
          </label>
          <label className="field">
            <span className="micro">Operator</span>
            <input className="input mono" value={actor} onChange={(event) => setActor(event.target.value)} placeholder="any operator" spellCheck={false} />
          </label>
          <div className="filters__end">
            <span className="muted">
              {entries.length} shown{filtered && page.data ? ` of ${page.data.total}` : ''}
            </span>
            {filtered && (
              <button
                type="button"
                className="btn btn--sm"
                onClick={() => {
                  setStation('');
                  setAction('');
                  setActor('');
                }}
              >
                Clear filters
              </button>
            )}
          </div>
        </div>

        {!page.data && !page.error && <CardSkeleton rows={4} />}
        {page.error && !page.data && (
          <p className="empty" role="alert">
            The audit log could not be loaded: {page.error.message}
          </p>
        )}
        {page.data && entries.length === 0 && <p className="empty">No audit entries match these filters.</p>}
        {days.map((group) => (
          <div key={group.label}>
            <h2 className="timeline__day micro">{group.label}</h2>
            <ol>
              {group.entries.map((entry) => (
                <AuditEvent key={entry.seq} entry={entry} now={now} />
              ))}
            </ol>
          </div>
        ))}
        {mayHaveOlder && (
          <div className="card__foot">
            <button type="button" className="btn" onClick={loadOlder} disabled={loadingOlder}>
              {loadingOlder ? 'Loading…' : 'Load older entries'}
            </button>
          </div>
        )}
      </section>
    </>
  );
}
