import type { ReactNode } from 'react';
import { formatMetres, formatWalk, lockerFree, openState } from '../../domain/format.ts';
import type { Poi } from '../../domain/types.ts';
import { CAT_COLOR, catInk, CategoryIcon } from '../../icons/index.tsx';
import { useT } from '../../i18n/index.ts';
import { CROWD_LABEL } from '../../i18n/strings.ts';
import { floorShort } from '../../state/derived.ts';
import { useApp } from '../../state/store.ts';
import { CrowdMeter, FloorTag, Pill } from '../ui/Pill.tsx';

export function PoiDot({ poi, size = 36 }: { poi: Poi; size?: number }) {
  const line = useApp((s) => (poi.lineId ? s.station.lines.find((l) => l.id === poi.lineId) : undefined));
  const track = poi.category === 'platform' ? (/(\d+)番線/.exec(poi.name.ja)?.[1] ?? null) : null;
  return (
    <span
      className="sn-row__icon sn-num"
      style={{
        width: size,
        height: size,
        background: line?.color ?? CAT_COLOR[poi.category],
        color: line ? '#fff' : catInk(poi.category),
        borderRadius: track ? 10 : undefined,
        font: track ? 'var(--sn-text-headline)' : undefined,
        fontWeight: 800,
      }}
      aria-hidden="true"
    >
      {track ?? <CategoryIcon category={poi.category} size={Math.round(size * 0.52)} />}
    </span>
  );
}

/** The one fact that matters most about a place, by kind — vacancy for lockers, crowding for cafes… */
export function PoiStatus({ poi }: { poi: Poi }) {
  const { t } = useT();
  const blocked = useApp((s) => (poi.connectorId ? s.blocked.includes(poi.connectorId) : false));
  const station = useApp((s) => s.station);
  if (poi.category === 'elevator') {
    if (blocked) return <Pill tone="danger">{t('outOfService')}</Pill>;
    return <span>{poi.serves?.map((id) => floorShort(station, id)).join(' · ')}</span>;
  }
  if (poi.locker) {
    const free = lockerFree(poi.locker);
    if (free == null) return <span>{t('vacancy')} {t('unknown')}</span>;
    if (free === 0) return <Pill tone="danger">{t('full')}</Pill>;
    return (
      <Pill tone="ok" className="sn-num">
        {t('free')} {free}
      </Pill>
    );
  }
  const open = openState(poi.hours);
  if (open && !open.open) return <span>{t(open.label)}</span>;
  if (poi.crowd != null)
    return (
      <span className="inline-flex items-center gap-1.5" style={{ color: poi.crowd >= 2 ? 'var(--sn-color-warn)' : undefined }}>
        <CrowdMeter level={poi.crowd} />
        {t(CROWD_LABEL[poi.crowd])}
      </span>
    );
  if (poi.icOnly) return <Pill tone="ic">{t('icOnly')}</Pill>;
  if (poi.category === 'restroom' && poi.accessible) return <span>{t('filterAccessible')}</span>;
  if (poi.category === 'restroom' || poi.category === 'gate' || poi.category === 'exit' || poi.category === 'platform') return null;
  return <span>{t(poi.kind)}</span>;
}

function highlight(name: string, range: [number, number] | null | undefined): ReactNode {
  if (!range) return name;
  return (
    <>
      {name.slice(0, range[0])}
      <mark>{name.slice(range[0], range[1])}</mark>
      {name.slice(range[1])}
    </>
  );
}

export function PoiRow({
  poi,
  alias,
  cost,
  range,
  onSelect,
}: {
  poi: Poi;
  alias?: string;
  cost: number;
  range?: [number, number] | null;
  onSelect(poi: Poi): void;
}) {
  const { t, locale } = useT();
  const station = useApp((s) => s.station);
  const official = poi.name[locale];
  return (
    <button type="button" className="sn-row" onClick={() => onSelect(poi)}>
      <PoiDot poi={poi} />
      <span className="sn-row__main">
        <span className="sn-row__title sn-clamp-2">
          {alias ? alias : highlight(official, range)}
        </span>
        {alias && alias !== official && <span className="sn-sub sn-clamp-1 block">{official}</span>}
        <span className="sn-row__meta">
          <FloorTag>{floorShort(station, poi.levelId)}</FloorTag>
          <span>{poi.zone === 'paid' ? t('paid') : t('unpaid')}</span>
          <PoiStatus poi={poi} />
        </span>
      </span>
      <span className="sn-row__time sn-num">
        {formatWalk(cost, locale)}
        {Number.isFinite(cost) && <small>{formatMetres(cost)}</small>}
      </span>
    </button>
  );
}
