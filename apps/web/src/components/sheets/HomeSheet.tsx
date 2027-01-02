import { ChevronRight, Download, MapPin, Star } from 'lucide-react';
import { useMemo } from 'react';
import { formatWalk } from '../../domain/format.ts';
import type { CategoryId, Poi } from '../../domain/types.ts';
import { CATEGORY_ORDER, CategoryIcon, PoiTile } from '../../icons/index.tsx';
import { StaNaviIcon } from '../../icons/stanavi.tsx';
import { countLabel, formatStr, pickL10n, useT } from '../../i18n/index.ts';
import { CATEGORY_LABEL } from '../../i18n/strings.ts';
import { prefetchOnIntent } from '../../lib/lazyPart.tsx';
import { floorShort, useCostOf, useHasPosition, useSavedSpots } from '../../state/derived.ts';
import { derivePositionStatus } from '../../state/positionState.ts';
import { useApp } from '../../state/store.ts';
import { knzRuntime } from '../../wasm/runtime.ts';
import { Button } from '../ui/Button.tsx';
import { Chip } from '../ui/Chip.tsx';
import { FloorTag, Pill } from '../ui/Pill.tsx';
import { categorySheet, detailSheet } from '../lazy.tsx';
import { PoiRow } from './PoiRow.tsx';
import { WorldResults } from './SearchSheet.tsx';
import { useStationPair, useWorld } from '../../state/world.ts';

/** "青葉線 1番線（星見ヶ原方面）" or "１番線" → the part a hurrying person reads: the direction. */
export function platformParts(p: Poi, locale: 'ja' | 'en') {
  const jaRaw = p.name.ja.replace(/[０-９]/g, (c) => String.fromCharCode(c.charCodeAt(0) - 0xfee0));
  const ja = /^(.*?)\s*(\d+)番線(?:（(.+)）)?/.exec(jaRaw);
  const en = /(?:Track|Platform)\s*(\d+)(?:\s*—\s*(.+))?/i.exec(p.name.en);
  return {
    track: ja?.[2] ?? en?.[1] ?? '',
    direction: (locale === 'ja' ? ja?.[3] : en?.[2]) ?? p.name[locale],
  };
}

/**
 * Sits right under the search field in `home` mode — the ~164 pt peek: My Spots and the
 * data-driven quick-chips, nothing else, so ~70 % of the map stays visible. Platforms,
 * "Nearest now" and the full category list live one detent up.
 */
export function HomeHeader() {
  const { t } = useT();
  const { snapshot, flat } = useWorld();
  const pair = useStationPair();
  const world = knzRuntime.world;
  if (!snapshot || !world) return <StationHeader />;
  const id = snapshot.target ?? snapshot.station_id ?? snapshot.wanted_station_id;
  const station = id && world.info(id);
  const wanted = snapshot.wanted_station_id;
  const retry = snapshot.retry_station_id && snapshot.retry_station_id === wanted;
  return (
    <>
      <div className="px-4 pb-2 flex flex-wrap items-center gap-2" data-sheet-ignore>
        {!world.transit && !world.assets.stations && <Pill tone="warn">{t('worldDemo')}</Pill>}
        <span role="status" className="sn-row__title">{station ? t(station.name) : t('worldMap')}</span>
        {flat && <p className="sn-sub m-0">{t('worldFlat')}</p>}
        {retry ? (
          <div role="alert" className="flex items-center gap-2">
            <span className="sn-sub">{t('worldUnavailable')}</span>
            <Button size="sm" onClick={() => world.retry()}>{t('worldRetry')}</Button>
          </div>
        ) : snapshot.download_bytes && wanted ? (
          <Button size="sm" onClick={() => world.downloadWanted(wanted)}>
            <Download size={16} aria-hidden /> {t('load')} · {Math.ceil(snapshot.download_bytes / 100_000) / 10} MB
          </Button>
        ) : snapshot.request && (
          <span role="status" className="sn-sub">
            {t('loadingStation')} {snapshot.progress && `${Math.floor(snapshot.progress.fraction * 100)}%`}
          </span>
        )}
        {id && station && id === snapshot.station_id && (
          <div role="group" aria-label={t(station.name)} className="flex gap-2">
            <Button size="sm" variant={pair.from === id ? 'primary' : 'soft'} aria-pressed={pair.from === id}
              onClick={() => useStationPair.setState({ from: id, to: pair.to === id ? null : pair.to })}>
              {t('worldFromHere')}
            </Button>
            <Button size="sm" variant={pair.to === id ? 'primary' : 'soft'} aria-pressed={pair.to === id}
              onClick={() => useStationPair.setState({ to: id, from: pair.from === id ? null : pair.from })}>
              {t('worldToHere')}
            </Button>
          </div>
        )}
      </div>
      {snapshot.station_id && <StationHeader />}
    </>
  );
}

function StationHeader() {
  const { t, lang } = useT();
  const station = useApp((s) => s.station);
  const savedSpots = useSavedSpots();
  const openCategory = useApp((s) => s.openCategory);
  const positionAvailable = useApp((s) => s.positionAvailable);
  const zoneAmbiguous = useApp((s) => s.zoneAmbiguous);
  const positionAccuracyM = useApp((s) => s.positionAccuracyM);
  const floorLocked = useApp((s) => s.floorLocked);
  const floorConfidence = useApp((s) => s.floorConfidence);
  const suggestedLevelId = useApp((s) => s.suggestedLevelId);
  const { openZoneDialog, confirmFloor, showToast } = useApp.getState();
  const positionStatus = derivePositionStatus(positionAvailable, {
    zoneAmbiguous,
    accuracyM: positionAccuracyM,
    floorLocked,
    floorConfidence,
  });
  const suggestedFloor = suggestedLevelId ? floorShort(station, suggestedLevelId) || suggestedLevelId : null;
  const available = useMemo(() => new Set(station.pois.map((p) => p.category)), [station]);
  const savedCount = savedSpots.length;

  return (
    <div className="pb-1.5">
      {/* .sn-chips carries 4 px above and below so a 36 px chip keeps a 44 px target; the margins net that out */}
      <div className="sn-chips -mt-1" role="group" aria-label={t('categories')} data-sheet-ignore {...prefetchOnIntent(categorySheet)}>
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
        {station.quickChips.length > 0
          ? station.quickChips.map((chip) => (
              <Chip key={chip.id} icon={<StaNaviIcon iconId={chip.iconId} size={19} />} onClick={() => openCategory(chip.id)}>
                {t(chip.label)}
              </Chip>
            ))
          : CATEGORY_ORDER.filter((c) => available.has(c)).map((c) => (
              <Chip key={c} icon={<CategoryIcon category={c} size={17} />} onClick={() => openCategory(c)}>
                {t(CATEGORY_LABEL[c])}
              </Chip>
            ))}
      </div>

      {(positionStatus === 'ambiguous' || zoneAmbiguous || suggestedFloor) && (
        <div className="px-4 pt-2 flex flex-wrap items-center gap-2" data-sheet-ignore>
          {positionStatus === 'ambiguous' && (
            <Pill tone="warn" data-testid="position-status-badge">
              {zoneAmbiguous ? t('positionAmbiguous') : t('positionApproximate')}
            </Pill>
          )}
          {zoneAmbiguous && (
            <Button size="sm" variant="tinted" data-testid="zone-ambiguous-chip" onClick={openZoneDialog}>
              {t('zoneAmbiguousPrompt')}
            </Button>
          )}
          {suggestedLevelId && suggestedFloor && (
            <Button
              size="sm"
              variant="tinted"
              data-testid="browse-arrived-floor-chip"
              onClick={() => {
                confirmFloor(suggestedLevelId);
                showToast(t('positionUpdatedToast'));
              }}
            >
              {formatStr('arrivedOnFloor', lang, { floor: suggestedFloor })}
            </Button>
          )}
        </div>
      )}
    </div>
  );
}

const NEAREST: CategoryId[] = ['restroom', 'locker', 'elevator', 'gate', 'food'];

export function HomeBody() {
  const { t } = useT();
  const snapshot = useWorld(s => s.snapshot);
  if (!snapshot || snapshot.station_id) return <StationBody />;
  return (
    <section>
      <h2 className="sn-sec__title px-4">{t('nearbyStations')}</h2>
      <WorldResults hits={knzRuntime.world?.search('') ?? []} />
    </section>
  );
}

function StationBody() {
  const { t, locale, lang } = useT();
  const station = useApp((s) => s.station);
  const savedSpots = useSavedSpots();
  const blocked = useApp((s) => s.blocked);
  const selectPoi = useApp((s) => s.selectPoi);
  const openSavedSpot = useApp((s) => s.openSavedSpot);
  const planRoute = useApp((s) => s.planRoute);
  const openCategory = useApp((s) => s.openCategory);
  const hereNodeId = useApp((s) => s.hereNodeId);
  const profile = useApp((s) => s.profile);
  const sceneVersion = useApp((s) => s.sceneVersion);
  const costOf = useCostOf();
  const hasPosition = useHasPosition();
  const platforms = useMemo(() => {
    const list = station.pois.filter((p) => p.category === 'platform');
    return list.sort((a, b) => Number(platformParts(a, 'ja').track || 999) - Number(platformParts(b, 'ja').track || 999));
  }, [station]);

  // One place per kind from one `search.nearest` call: the same-zone hero while we have a position,
  // the best-known one when we do not.
  const picks = useMemo(() => {
    const kinds = NEAREST.filter((c) => station.pois.some((p) => p.category === c));
    const res = hasPosition ? knzRuntime.nearest(kinds, lang, hereNodeId, profile) : null;
    const byId = new Map(station.pois.map((p) => [p.id, p]));
    return kinds
      .map((c, i) => {
        const hero = res?.groups[i]?.hero;
        if (hero) return byId.get(hero.poi_id);
        const list = station.pois.filter((p) => p.category === c && (!hasPosition || Number.isFinite(costOf(p))));
        return hasPosition ? list.sort((a, b) => costOf(a) - costOf(b))[0] : list.sort((a, b) => b.priority - a.priority)[0];
      })
      .filter((p): p is Poi => !!p);
    // sceneVersion / blocked: outages and package swaps change the answer
  }, [station, costOf, hasPosition, lang, hereNodeId, profile, sceneVersion, blocked]);
  const elevators = station.elevators;
  const down = elevators.filter((e) => blocked.includes(e.assetId));

  return (
    <>
      {/* Reserved empty banner slot for future station announcements (zero height / zero visual clutter). */}
      <div className="sn-home-banner-slot" data-slot="home-banner" aria-hidden="true" />

      {platforms.length > 0 && (
        <div className="sn-chips sn-linecards mt-1" role="group" aria-label={t('platforms')} data-sheet-ignore {...prefetchOnIntent(detailSheet)}>
          {platforms.map((p) => {
            const line = station.lines.find((l) => l.id === p.lineId);
            const { direction } = platformParts(p, locale);
            return (
              <button key={p.id} type="button" className="sn-linecard" onClick={() => selectPoi(p.id)} aria-label={pickL10n(p.name, lang)}>
                <PoiTile poi={p} line={line} surface="list" size={34} />
                <span className="min-w-0">
                  {/* the card is a departure board: the destination alone, "for" is implied */}
                  <span className="block sn-row__title truncate">{direction.replace(/^for\s+/, '')}</span>
                  <span className="flex items-center gap-1.5 sn-sub whitespace-nowrap">
                    <FloorTag>{floorShort(station, p.levelId)}</FloorTag>
                    {hasPosition && <span className="sn-sign">{formatWalk(costOf(p), lang)}</span>}
                    {line && <span className="min-w-0 truncate">{pickL10n(line.name, lang)}</span>}
                  </span>
                </span>
              </button>
            );
          })}
        </div>
      )}

      <section className="pt-1">
        <h2 className="sn-sec__title px-4">{hasPosition ? t('nearestNow') : t('nearbyNoGps')}</h2>
        {picks.map((p) => (
          <PoiRow key={p.id} poi={p} cost={costOf(p)} onSelect={(x) => selectPoi(x.id)} onRoute={hasPosition ? (x) => planRoute(x.id) : undefined} />
        ))}
      </section>

      {station.categories.length > 0 && (
        <section className="mt-5">
          <h2 className="sn-sec__title px-4">{t('categories')}</h2>
          <ul className="sn-catlist" data-sheet-ignore {...prefetchOnIntent(categorySheet)}>
            {station.categories.map((c) => (
              <li key={c.id}>
                <button type="button" className="sn-catlist__item" onClick={() => openCategory(c.id)}>
                  <StaNaviIcon iconId={c.iconId} size={22} />
                  <span className="flex-1 min-w-0 sn-clamp-1">{t(c.label)}</span>
                  <span className="sn-sub sn-sign">{c.count}</span>
                  <ChevronRight size={16} strokeWidth={2.2} aria-hidden className="sn-catlist__chev" />
                </button>
              </li>
            ))}
          </ul>
        </section>
      )}

      <section className="mt-5">
        <h2 className="sn-sec__title px-4">
          {t('mySpots')}
          {savedSpots.length > 0 && (
            <button type="button" className="sn-link" onClick={() => openCategory('saved')}>
              {countLabel(savedSpots.length, lang)}
            </button>
          )}
        </h2>
        {savedSpots.length === 0 ? (
          <p className="sn-sub px-4 m-0">{t('mySpotsEmpty')}</p>
        ) : (
          savedSpots.slice(0, 3).map((r) =>
            r.poi ? (
              <PoiRow key={r.spot.id} poi={r.poi} alias={r.spot.name} cost={costOf(r.poi)} onSelect={() => openSavedSpot(r.spot.id)} />
            ) : (
              <button key={r.spot.id} type="button" className="sn-row" onClick={() => openSavedSpot(r.spot.id)}>
                <span
                  className="flex items-center justify-center rounded-lg flex-none"
                  style={{ width: 34, height: 34, background: 'color-mix(in srgb, var(--sn-color-star) 18%, transparent)' }}
                  aria-hidden="true"
                >
                  <MapPin size={17} strokeWidth={2.2} color="var(--sn-color-star)" />
                </span>
                <span className="sn-row__main">
                  <span className="block sn-row__title truncate">{r.spot.name}</span>
                  <span className="flex items-center gap-1.5 sn-sub">
                    {r.floorShortName && <FloorTag>{r.floorShortName}</FloorTag>}
                    <span>{t('mapPoint')}</span>
                  </span>
                </span>
              </button>
            ),
          )
        )}
      </section>

      {elevators.length > 0 && (
        <section className="mt-5">
          <h2 className="sn-sec__title px-4">{t('facilityStatus')}</h2>
          <button type="button" className="sn-row" onClick={() => openCategory('elevator')}>
            <span className="sn-status-dot" data-tone={down.length ? 'danger' : 'ok'} aria-hidden="true" />
            <span className="sn-row__main">
              <span className="block sn-row__title">{down.length ? `${down.map((e) => e.assetId).join(' · ')} ${t('outOfService')}` : t('allElevatorsOk')}</span>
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
