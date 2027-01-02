import { CornerUpRight } from 'lucide-react';
import { useMemo, useState, type ReactNode } from 'react';
import { isDevBuild } from '../../data/aboutContent.ts';
import { BADGE_LABEL } from '../../data/placeContent.ts';
import { matchStoreProfile } from '../../data/storePages.ts';
import { formatMetres, formatWalk, lockerFree, openState, yen } from '../../domain/format.ts';
import type { Poi } from '../../domain/types.ts';
import { PoiTile } from '../../icons/index.tsx';
import { StaNaviIcon } from '../../icons/stanavi.tsx';
import { pickL10n, secondaryJa, useT } from '../../i18n/index.ts';
import { CROWD_LABEL } from '../../i18n/strings.ts';
import { prefetchOnIntent } from '../../lib/lazyPart.tsx';
import { floorShort, useHasPosition, useWalkOf } from '../../state/derived.ts';
import { useApp } from '../../state/store.ts';
import { CrowdIndicator, FloorTag, Pill } from '../ui/Pill.tsx';
import { detailSheet, routeSheet } from '../lazy.tsx';
import { AmenityStrip, LockerStrip } from './Facility.tsx';
import { useStoreHeroSrc } from './useStoreHero.ts';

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
  if (isDevBuild() && poi.locker) return lockerFree(poi.locker) == null ? <span>{t('vacancy')} {t('unknown')}</span> : null;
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
  onRoute,
}: {
  poi: Poi;
  alias?: string;
  cost: number;
  range?: [number, number] | null;
  inlineTime?: boolean;
  onSelect(poi: Poi): void;
  /** Trailing [Go →]: straight to the route preview, while a tap on the row still opens its detail. */
  onRoute?(poi: Poi): void;
}) {
  const { t, locale, lang } = useT();
  const station = useApp((s) => s.station);
  const storeProfiles = useApp((s) => s.storeProfiles);
  const store = useMemo(() => matchStoreProfile(poi, storeProfiles), [poi, storeProfiles]);
  const hasPosition = useHasPosition();
  const walk = useWalkOf()(poi);
  const official = pickL10n(poi.name, lang);
  const signage = secondaryJa(poi.name, lang);
  const heroSrc = useStoreHeroSrc(store);
  const contentLine = [store?.summary, ...(store?.badges ?? []).slice(0, 3).map((b) => BADGE_LABEL[b][lang])].filter(Boolean).join(' · ');
  const storeBadge = store ? (locale === 'ja' ? (store.category_badge_ja ?? store.category_badge) : store.category_badge) : null;

  const row = (
    <button type="button" className="sn-row" onClick={() => onSelect(poi)} {...prefetchOnIntent(detailSheet)}>
      {heroSrc ? <StoreThumb key={heroSrc} poi={poi} src={heroSrc} /> : <PoiBadge poi={poi} />}
      <span className="sn-row__main">
        <span className="sn-row__title sn-clamp-2">{alias ? alias : highlight(official, range)}</span>
        {signage && !alias && (
          <span lang="ja" className="sn-signage-ja sn-clamp-1">
            {signage}
          </span>
        )}
        {alias && alias !== official && <span className="sn-sub sn-clamp-1 block">{official}</span>}
        <span className="sn-row__meta">
          <FloorTag>{store?.floor_label || floorShort(station, poi.levelId)}</FloorTag>
          {station.hasZones && <span>{poi.zone === 'paid' ? t('paid') : t('unpaid')}</span>}
          {inlineTime && hasPosition && Number.isFinite(cost) && <span className="sn-sign">{formatWalk(cost, lang)}</span>}
          {storeBadge ? <span className="sn-row__store-badge">{storeBadge}</span> : <PoiStatus poi={poi} />}
        </span>
        {contentLine && <span className="sn-sub sn-clamp-1 block">{contentLine}</span>}
        {poi.restroom && <AmenityStrip amenities={poi.restroom} />}
        {isDevBuild() && poi.locker && <LockerStrip rows={poi.locker.rows} />}
      </span>
      {/* a walking time is only ever shown from a known position */}
      {!inlineTime && hasPosition && (
        <span className="sn-row__time sn-sign">
          {formatWalk(cost, lang)}
          {/* real walked metres from Rust — never seconds reinterpreted as metres */}
          {Number.isFinite(cost) && walk && <small>{formatMetres(walk.walkM)}</small>}
        </span>
      )}
    </button>
  );
  if (!onRoute) return row;
  const unreachable = hasPosition && !Number.isFinite(cost);
  return (
    <div className="sn-row-route">
      <div className="flex-1 min-w-0">{row}</div>
      <button
        type="button"
        className="sn-saved-route sn-row-route__go"
        disabled={unreachable}
        aria-label={`${t('routeAction')}: ${alias ?? official}`}
        onClick={() => onRoute(poi)}
        {...prefetchOnIntent(routeSheet)}
      >
        <CornerUpRight size={15} strokeWidth={2.6} aria-hidden />
        <span>{t('routeAction')}</span>
      </button>
    </div>
  );
}

/** Full-width #1 same-zone pick above a result list: minutes, floor, gate note, one-tap route. */
export function HeroCard({ poi, cost, onSelect, onRoute }: { poi: Poi; cost: number; onSelect(poi: Poi): void; onRoute(poi: Poi): void }) {
  const { t, lang } = useT();
  const signage = secondaryJa(poi.name, lang);
  const station = useApp((s) => s.station);
  const walk = useWalkOf()(poi);
  const zoneNote =
    walk?.zone === 'via_gate'
      ? walk.viaGate
        ? `${t('throughGate')} ${pickL10n(walk.viaGate, lang)}`
        : t('viaGate')
      : station.hasZones
        ? t('sameSideOfGates')
        : null;
  return (
    <div className="sn-hero" data-sheet-ignore>
      <button type="button" className="sn-hero__main" onClick={() => onSelect(poi)}>
        <PoiBadge poi={poi} size={40} />
        <span className="min-w-0 flex-1">
          <span className="sn-hero__eyebrow">{t('nearestPick')}</span>
          <span className="block sn-row__title sn-clamp-2">{pickL10n(poi.name, lang)}</span>
          {signage && (
            <span lang="ja" className="sn-signage-ja sn-clamp-1">
              {signage}
            </span>
          )}
          <span className="sn-row__meta">
            <FloorTag>{floorShort(station, poi.levelId)}</FloorTag>
            {zoneNote && <span>{zoneNote}</span>}
          </span>
        </span>
        <span className="sn-row__time sn-sign">
          {formatWalk(cost, lang)}
          {walk && <small>{formatMetres(walk.walkM)}</small>}
        </span>
      </button>
      <button type="button" className="sn-hero__go" aria-label={`${t('routeAction')}: ${pickL10n(poi.name, lang)}`} onClick={() => onRoute(poi)}>
        <CornerUpRight size={17} strokeWidth={2.6} aria-hidden />
        <span>{t('routeAction')}</span>
      </button>
    </div>
  );
}
