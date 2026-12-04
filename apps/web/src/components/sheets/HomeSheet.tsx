import { useMemo } from 'react';
import { formatWalk } from '../../domain/format.ts';
import type { CategoryId, Poi } from '../../domain/types.ts';
import { CAT_COLOR, catInk, CategoryIcon } from '../../icons/index.tsx';
import { countLabel, useT } from '../../i18n/index.ts';
import { CATEGORY_LABEL } from '../../i18n/strings.ts';
import { floorShort, useCostOf } from '../../state/derived.ts';
import { useApp } from '../../state/store.ts';
import { CHIP_ORDER } from '../chrome/CategoryChips.tsx';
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
 * Lives right beneath the Bottom Sheet Search Bar in `home` mode (thumb zone):
 *   1. Compact horizontal scrollable category pill chips
 *   2. Compact direction-based Platform Quick Cards
 */
export function HomeHeader() {
  const { t, locale } = useT();
  const station = useApp((s) => s.station);
  const selectPoi = useApp((s) => s.selectPoi);
  const openCategory = useApp((s) => s.openCategory);
  const costOf = useCostOf();
  const available = useMemo(() => new Set(station.pois.map((p) => p.category)), [station]);
  const platforms = useMemo(
    () => station.pois.filter((p) => p.category === 'platform').sort((a, b) => costOf(a) - costOf(b)),
    [station, costOf],
  );

  return (
    <div className="pb-2.5">
      <div className="sn-chips px-4 pb-2.5" role="group" aria-label={t('categories')} data-sheet-ignore>
        {CHIP_ORDER.filter((c) => available.has(c)).map((c) => (
          <Chip
            key={c}
            flat
            className="sn-chip--thumb"
            icon={<CategoryIcon category={c} size={13} />}
            dotColor={CAT_COLOR[c]}
            dotInk={catInk(c)}
            onClick={() => openCategory(c)}
          >
            {t(CATEGORY_LABEL[c])}
          </Chip>
        ))}
      </div>

      {platforms.length > 0 && (
        <div className="sn-chips px-4" role="group" aria-label={t('platforms')} data-sheet-ignore>
          {platforms.map((p) => {
            const line = station.lines.find((l) => l.id === p.lineId);
            const { track, direction } = platformParts(p, locale);
            return (
              <button key={p.id} type="button" className="sn-linecard" onClick={() => selectPoi(p.id)} aria-label={p.name[locale]}>
                <span className="sn-linebadge sn-num" style={{ color: line?.color ?? 'var(--sn-color-cat-platform)' }}>
                  <span>{track || line?.symbol}</span>
                </span>
                <span className="min-w-0">
                  <span className="block sn-row__title whitespace-nowrap">{direction}</span>
                  <span className="flex items-center gap-1.5 sn-sub whitespace-nowrap">
                    <FloorTag>{floorShort(station, p.levelId)}</FloorTag>
                    <span className="sn-num">{formatWalk(costOf(p), locale)}</span>
                    {line && <span>· {line.name[locale]}</span>}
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

  const nearest = useMemo(
    () =>
      NEAREST.map((c) => station.pois.filter((p) => p.category === c).sort((a, b) => costOf(a) - costOf(b))[0]).filter((p): p is Poi => !!p && Number.isFinite(costOf(p))),
    [station, costOf],
  );
  const savedPois = saved.map((id) => station.pois.find((p) => p.id === id)).filter((p): p is Poi => !!p);
  const elevators = station.pois.filter((p) => p.category === 'elevator' && p.connectorId);
  const down = elevators.filter((p) => blocked.includes(p.connectorId!));

  return (
    <>
      <section className="pt-1">
        <h2 className="sn-sec__title px-4">{t('nearby')}</h2>
        {nearest.map((p) => (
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
        <section className="mt-5 px-4">
          <h2 className="sn-sec__title">{t('facilityStatus')}</h2>
          <button type="button" className="sn-card sn-statuscard" onClick={() => openCategory('elevator')}>
            <span className="sn-statuscard__dot" data-tone={down.length ? 'danger' : 'ok'} aria-hidden="true" />
            <span className="flex-1 min-w-0 text-left">
              <span className="block sn-row__title">
                {down.length ? `${down.map((p) => p.connectorId).join(' · ')} ${t('outOfService')}` : t('allElevatorsOk')}
              </span>
              <span className="sn-sub">
                {t('elevatorCount')} {elevators.length - down.length}/{elevators.length} {t('inService')}
              </span>
            </span>
          </button>
        </section>
      )}

      <p className="sn-sub px-4 mt-6 mb-0 text-center">{t('prototypeNote')}</p>
    </>
  );
}
