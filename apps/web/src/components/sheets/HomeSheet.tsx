import { Star } from 'lucide-react';
import { useMemo } from 'react';
import { formatWalk } from '../../domain/format.ts';
import type { CategoryId, Poi } from '../../domain/types.ts';
import { CATEGORY_ORDER, CategoryIcon, PoiTile } from '../../icons/index.tsx';
import { countLabel, useT } from '../../i18n/index.ts';
import { CATEGORY_LABEL } from '../../i18n/strings.ts';
import { compareCost, floorShort, useCostOf, useHasPosition } from '../../state/derived.ts';
import { useApp } from '../../state/store.ts';
import { Chip } from '../ui/Chip.tsx';
import { FloorTag } from '../ui/Pill.tsx';
import { PoiRow } from './PoiRow.tsx';

/** "青葉線 1番線（星見ヶ原方面）" → the part a hurrying person reads: the direction. */
export function platformParts(p: Poi, locale: 'ja' | 'en') {
  const ja = /^(.*?)\s*(\d+)番線(?:（(.+)）)?/.exec(p.name.ja);
  const en = /Track (\d+)(?:\s*—\s*(.+))?/.exec(p.name.en);
  return {
    track: ja?.[2] ?? en?.[1] ?? '',
    direction: (locale === 'ja' ? ja?.[3] : en?.[2]) ?? p.name[locale],
  };
}

/**
 * Sits right under the search field in `home` mode:
 *   1. the categories, as flat pictogram chips
 *   2. the platforms, by direction, each on its line colour
 */
export function HomeHeader() {
  const { t, locale } = useT();
  const station = useApp((s) => s.station);
  const saved = useApp((s) => s.saved);
  const selectPoi = useApp((s) => s.selectPoi);
  const openCategory = useApp((s) => s.openCategory);
  const costOf = useCostOf();
  const hasPosition = useHasPosition();
  const available = useMemo(() => new Set(station.pois.map((p) => p.category)), [station]);
  const savedCount = useMemo(() => {
    const ids = new Set(station.pois.map((p) => p.id));
    return saved.filter((id) => ids.has(id)).length;
  }, [station, saved]);
  const platforms = useMemo(() => {
    const list = station.pois.filter((p) => p.category === 'platform');
    // nearest first while we know where you are; by track number when we do not
    return hasPosition ? list.sort((a, b) => compareCost(costOf(a), costOf(b))) : list.sort((a, b) => Number(platformParts(a, 'ja').track) - Number(platformParts(b, 'ja').track));
  }, [station, costOf, hasPosition]);

  return (
    <div className="pb-1.5">
      {/* .sn-chips carries 4 px above and below so a 36 px chip keeps a 44 px target; the margins net that out */}
      <div className="sn-chips -mt-1" role="group" aria-label={t('categories')} data-sheet-ignore>
        <Chip
          icon={
            <Star
              size={16}
              strokeWidth={2.3}
              fill={savedCount > 0 ? 'var(--sn-color-star)' : 'none'}
              color={savedCount > 0 ? 'var(--sn-color-star)' : 'currentColor'}
              aria-hidden
            />
          }
          onClick={() => openCategory('saved')}
        >
          <span>{t('mySpots')}</span>
          {savedCount > 0 && <span className="sn-chip__badge sn-sign">{savedCount}</span>}
        </Chip>
        {CATEGORY_ORDER.filter((c) => available.has(c)).map((c) => (
          <Chip key={c} icon={<CategoryIcon category={c} size={17} />} onClick={() => openCategory(c)}>
            {t(CATEGORY_LABEL[c])}
          </Chip>
        ))}
      </div>

      {platforms.length > 0 && (
        <div className="sn-chips sn-linecards mt-0.5" role="group" aria-label={t('platforms')} data-sheet-ignore>
          {platforms.map((p) => {
            const line = station.lines.find((l) => l.id === p.lineId);
            const { direction } = platformParts(p, locale);
            return (
              <button key={p.id} type="button" className="sn-linecard" onClick={() => selectPoi(p.id)} aria-label={p.name[locale]}>
                <PoiTile poi={p} line={line} surface="list" size={34} />
                <span className="min-w-0">
                  {/* the card is a departure board: the destination alone, "for" is implied */}
                  <span className="block sn-row__title truncate">{direction.replace(/^for\s+/, '')}</span>
                  <span className="flex items-center gap-1.5 sn-sub whitespace-nowrap">
                    <FloorTag>{floorShort(station, p.levelId)}</FloorTag>
                    {hasPosition && <span className="sn-sign">{formatWalk(costOf(p), locale)}</span>}
                    {line && <span className="min-w-0 truncate">{line.name[locale]}</span>}
                  </span>
                </span>
              </button>
            );
          })}
        </div>
      )}
    </div>
  );
}

const NEAREST: CategoryId[] = ['restroom', 'locker', 'elevator', 'gate', 'food'];

export function HomeBody() {
  const { t, locale } = useT();
  const station = useApp((s) => s.station);
  const saved = useApp((s) => s.saved);
  const savedNames = useApp((s) => s.savedNames);
  const blocked = useApp((s) => s.blocked);
  const selectPoi = useApp((s) => s.selectPoi);
  const openCategory = useApp((s) => s.openCategory);
  const costOf = useCostOf();
  const hasPosition = useHasPosition();

  // One place per kind: the nearest while we have a position, the best-known one when we do not.
  const picks = useMemo(
    () =>
      NEAREST.map((c) => {
        const list = station.pois.filter((p) => p.category === c && Number.isFinite(costOf(p)));
        return hasPosition ? list.sort((a, b) => costOf(a) - costOf(b))[0] : list.sort((a, b) => b.priority - a.priority)[0];
      }).filter((p): p is Poi => !!p),
    [station, costOf, hasPosition],
  );
  const savedPois = saved.map((id) => station.pois.find((p) => p.id === id)).filter((p): p is Poi => !!p);
  const elevators = station.pois.filter((p) => p.category === 'elevator' && p.connectorId);
  const down = elevators.filter((p) => blocked.includes(p.connectorId!));

  return (
    <>
      <section className="pt-1">
        <h2 className="sn-sec__title px-4">{hasPosition ? t('nearby') : t('nearbyNoGps')}</h2>
        {picks.map((p) => (
          <PoiRow key={p.id} poi={p} cost={costOf(p)} onSelect={(x) => selectPoi(x.id)} />
        ))}
      </section>

      <section className="mt-5">
        <h2 className="sn-sec__title px-4">
          {t('mySpots')}
          {savedPois.length > 0 && (
            <button type="button" className="sn-link" onClick={() => openCategory('saved')}>
              {countLabel(savedPois.length, locale)}
            </button>
          )}
        </h2>
        {savedPois.length === 0 ? (
          <p className="sn-sub px-4 m-0">{t('mySpotsEmpty')}</p>
        ) : (
          savedPois.slice(0, 3).map((p) => <PoiRow key={p.id} poi={p} alias={savedNames[p.id]} cost={costOf(p)} onSelect={(x) => selectPoi(x.id)} />)
        )}
      </section>

      {elevators.length > 0 && (
        <section className="mt-5">
          <h2 className="sn-sec__title px-4">{t('facilityStatus')}</h2>
          <button type="button" className="sn-row" onClick={() => openCategory('elevator')}>
            <span className="sn-status-dot" data-tone={down.length ? 'danger' : 'ok'} aria-hidden="true" />
            <span className="sn-row__main">
              <span className="block sn-row__title">{down.length ? `${down.map((p) => p.connectorId).join(' · ')} ${t('outOfService')}` : t('allElevatorsOk')}</span>
              <span className="sn-sub">
                {t('elevatorCount')}{' '}
                <span className="sn-sign">
                  {elevators.length - down.length}/{elevators.length}
                </span>{' '}
                {t('inService')}
              </span>
            </span>
          </button>
        </section>
      )}

      <p className="sn-sub px-4 mt-6 mb-0 text-center">{t('prototypeNote')}</p>
    </>
  );
}
