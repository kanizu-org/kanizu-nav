import { useMemo, useState, type ReactNode } from 'react';
import { matchStoreProfile, resolveHeroImageUrl } from '../../data/storePages.ts';
import { formatMetres, formatWalk, lockerFree, openState, yen } from '../../domain/format.ts';
import type { Poi } from '../../domain/types.ts';
import { PoiTile } from '../../icons/index.tsx';
import { StaNaviIcon } from '../../icons/stanavi.tsx';
import { useT } from '../../i18n/index.ts';
import { CROWD_LABEL } from '../../i18n/strings.ts';
import { floorShort, useHasPosition } from '../../state/derived.ts';
import { useApp } from '../../state/store.ts';
import { CrowdIndicator, FloorTag, Pill } from '../ui/Pill.tsx';
import { AmenityStrip, LockerStrip } from './Facility.tsx';

/** A place as its canonical Sta.Navi pictogram, falling back to boxed picto for line badges or outages. */
export function PoiBadge({ poi, size = 36, surface = 'list' }: { poi: Poi; size?: number; surface?: 'map' | 'list' }) {
  const line = useApp((s) => (poi.lineId ? s.station.lines.find((l) => l.id === poi.lineId) : undefined));
  const blocked = useApp((s) => (poi.connectorId ? s.blocked.includes(poi.connectorId) : false));
  if (poi.stanaviIcon && poi.category !== 'platform' && !blocked) {
    return <StaNaviIcon iconId={poi.stanaviIcon} category={poi.category} size={size} />;
  }
  return <PoiTile poi={poi} line={line} blocked={blocked} surface={surface} size={size} />;
}

function StoreThumb({ poi, src }: { poi: Poi; src: string }) {
  const [failed, setFailed] = useState(false);
  if (failed) return <PoiBadge poi={poi} />;
  return <img src={src} alt="" className="sn-row__thumb" loading="lazy" onError={() => setFailed(true)} />;
}

/** The one fact that matters most about a place, by kind — floors served for a lift, crowding for a cafe… */
export function PoiStatus({ poi }: { poi: Poi }) {
  const { t } = useT();
  const blocked = useApp((s) => (poi.connectorId ? s.blocked.includes(poi.connectorId) : false));
  const station = useApp((s) => s.station);
  if (poi.category === 'elevator') {
    if (blocked) return <Pill tone="danger">{t('outOfService')}</Pill>;
    return <span className="sn-sign">{poi.serves?.map((id) => floorShort(station, id)).join(' · ')}</span>;
  }
  const open = openState(poi.hours);
  if (open && !open.open) return <span>{t(open.label)}</span>;
  if (poi.counter)
    return (
      <span>
        {t('staffedCounter')} · <span className="sn-sign">{yen(poi.counter.priceYen)}</span>
      </span>
    );
  if (poi.locker) return lockerFree(poi.locker) == null ? <span>{t('vacancy')} {t('unknown')}</span> : null;
  if (poi.crowd != null) return <CrowdIndicator level={poi.crowd} label={t(CROWD_LABEL[poi.crowd])} />;
  if (poi.icOnly) return <span>{t('icOnly')}</span>;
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
  inlineTime = false,
  onSelect,
}: {
  poi: Poi;
  alias?: string;
  cost: number;
  range?: [number, number] | null;
  inlineTime?: boolean;
  onSelect(poi: Poi): void;
}) {
  const { t, locale } = useT();
  const station = useApp((s) => s.station);
  const storeProfiles = useApp((s) => s.storeProfiles);
  const store = useMemo(() => matchStoreProfile(poi, storeProfiles), [poi, storeProfiles]);
  const hasPosition = useHasPosition();
  const official = poi.name[locale];
  const heroSrc = resolveHeroImageUrl(store?.hero_image);
  const storeBadge = store ? (locale === 'ja' ? (store.category_badge_ja ?? store.category_badge) : store.category_badge) : null;

  return (
    <button type="button" className="sn-row" onClick={() => onSelect(poi)}>
      {heroSrc ? <StoreThumb key={heroSrc} poi={poi} src={heroSrc} /> : <PoiBadge poi={poi} />}
      <span className="sn-row__main">
        <span className="sn-row__title sn-clamp-2">{alias ? alias : highlight(official, range)}</span>
        {alias && alias !== official && <span className="sn-sub sn-clamp-1 block">{official}</span>}
        <span className="sn-row__meta">
          <FloorTag>{store?.floor_label || floorShort(station, poi.levelId)}</FloorTag>
          {station.hasZones && <span>{poi.zone === 'paid' ? t('paid') : t('unpaid')}</span>}
          {inlineTime && hasPosition && Number.isFinite(cost) && <span className="sn-sign">{formatWalk(cost, locale)}</span>}
          {storeBadge ? <span className="sn-row__store-badge">{storeBadge}</span> : <PoiStatus poi={poi} />}
        </span>
        {poi.restroom && <AmenityStrip amenities={poi.restroom} />}
        {poi.locker && <LockerStrip rows={poi.locker.rows} />}
      </span>
      {/* a walking time is only ever shown from a known position */}
      {!inlineTime && hasPosition && (
        <span className="sn-row__time sn-sign">
          {formatWalk(cost, locale)}
          {Number.isFinite(cost) && <small>{formatMetres(cost)}</small>}
        </span>
      )}
    </button>
  );
}
