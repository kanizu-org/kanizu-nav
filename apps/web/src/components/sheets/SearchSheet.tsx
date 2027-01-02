import { ChevronRight, History, MapPin, SearchX, Star } from 'lucide-react';
import { useMemo } from 'react';
import type { CategoryId, Poi } from '../../domain/types.ts';
import { CATEGORY_ORDER, CategoryIcon, PictoTile, WayMark } from '../../icons/index.tsx';
import { StaNaviIcon } from '../../icons/stanavi.tsx';
import { countLabel, formatStr, pickL10n, useT } from '../../i18n/index.ts';
import { useWorld } from '../../state/world.ts';
import type { WorldHit } from '../../wasm/world.ts';
import { formatMetres } from '../../domain/format.ts';
import { CATEGORY_LABEL } from '../../i18n/strings.ts';
import { prefetchOnIntent } from '../../lib/lazyPart.tsx';
import { useCostOf, useHasPosition, useSavedSpots } from '../../state/derived.ts';
import { useApp } from '../../state/store.ts';
import { knzRuntime } from '../../wasm/runtime.ts';
import { Button } from '../ui/Button.tsx';
import { FloorTag } from '../ui/Pill.tsx';
import { categorySheet } from '../lazy.tsx';
import { PoiRow } from './PoiRow.tsx';

export function SearchHeader() {
  const { t, lang } = useT();
  const pick = useApp((s) => s.pick);
  const query = useApp((s) => s.query);
  const { hits, indexed, world } = useSearchHits();
  const count = hits.length + indexed.length;
  // One fixed-height line: the result count changes with every keystroke, the layout never does.
  return (
    <div className="px-4 pb-2 h-6 sn-sub flex items-center" aria-live="polite">
      {query.trim() ? countLabel(count, lang) : pick === 'from' ? t('searchFrom') : pick === 'to' ? t('searchTo') : world ? t('nearbyStations') : t('categories')}
    </div>
  );
}

function useSearchHits() {
  const station = useApp((s) => s.station);
  const sceneVersion = useApp((s) => s.sceneVersion);
  const query = useApp((s) => s.query);
  const lang = useApp((s) => s.lang);
  const hereNodeId = useApp((s) => s.hereNodeId);
  const profile = useApp((s) => s.profile);
  const hasPosition = useHasPosition();
  const pick = useApp(s => s.pick);
  const snapshot = useWorld(s => s.snapshot);
  const world = !pick && snapshot ? knzRuntime.world : null;
  const local = useMemo(() => {
    const poiById = new Map(station.pois.map(p => [p.id, p]));
    return knzRuntime.searchPois(query, lang, poiById, hasPosition ? hereNodeId : undefined, profile);
  }, [sceneVersion, query, lang, station, hasPosition, hereNodeId, profile]);
  const indexed = useMemo(() => world?.search(query.trim()) ?? [], [world, query, snapshot]);
  // Preserve both engines' ordering; don't show the same place twice.
  const hits = local.filter(({ poi }) => !indexed.some(h =>
    h.kind !== 'line' && h.station_id === station.meta.id &&
    ((h.kind === 'facility' && h.poi_id === poi.id) || (h.kind === 'exit' && h.node_id === poi.nodeId && poi.category === 'exit'))));
  return { hits, indexed, world };
}

function choose(hit: WorldHit, inside?: string) {
  useApp.getState().goHome();
  knzRuntime.world?.select(hit, inside);
}

export function WorldResults({ hits }: { hits: WorldHit[] }) {
  const { t } = useT();
  const kinds = { station: 'station', line: 'line', exit: 'worldExit', facility: 'worldFacility' } as const;
  return (
    <ul role="list" aria-label={t('worldSearch')} className="m-0 p-0 list-none">
      {hits.map(hit => {
        const station = hit.kind === 'line' ? undefined : knzRuntime.world?.info(hit.station_id);
        const context = hit.kind === 'line' ? hit.code : hit.kind === 'station' ? station?.station_codes.join(' · ')
          : station && t(station.name);
        const key = hit.kind === 'line' ? hit.line_id : `${hit.station_id}:${hit.kind}:${hit.kind === 'exit' ? hit.node_id : hit.kind === 'facility' ? hit.poi_id : ''}`;
        return (
          <li key={key}>
            <button type="button" className="sn-row" onClick={() => choose(hit)}>
              <MapPin size={20} aria-hidden="true" />
              <span className="sn-row__main">
                <span className="block sn-row__title">{t(hit.name)}</span>
                <span className="sn-sub">{t(kinds[hit.kind])} · {context}</span>
              </span>
              <span className="sn-sub sn-sign">{formatMetres(hit.distance_m)}</span>
            </button>
          </li>
        );
      })}
    </ul>
  );
}

export function SearchBody() {
  return (
    <div id="sn-search-results" onKeyDown={e => {
      if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return;
      e.preventDefault();
      const rows = Array.from(e.currentTarget.querySelectorAll<HTMLButtonElement>('button:not(:disabled)'));
      const index = rows.indexOf(e.target as HTMLButtonElement);
      const next = rows[index + (e.key === 'ArrowDown' ? 1 : -1)];
      (next ?? document.getElementById('sn-search-input'))?.focus();
    }}>
      <SearchContents />
    </div>
  );
}

function SearchContents() {
  const { t, lang } = useT();
  const station = useApp((s) => s.station);
  const query = useApp((s) => s.query);
  const pick = useApp((s) => s.pick);
  const savedSpots = useSavedSpots();
  const savedNames = useMemo(() => {
    const map: Record<string, string> = {};
    for (const r of savedSpots) {
      if (r.poi) map[r.poi.id] = r.spot.name;
    }
    return map;
  }, [savedSpots]);
  const recent = useApp((s) => s.recent);
  const { selectPoi, openSavedSpot, openCategory, setQuery, startMapPick } = useApp.getState();
  const costOf = useCostOf();
  const hasPosition = useHasPosition();
  const { hits, indexed, world } = useSearchHits();
  const q = query.trim();

  const available = useMemo(() => new Set(station.pois.map((p) => p.category)), [station]);
  const suggested = useMemo(
    () =>
      // one place per kind: nearest when positioned, alphabetical name order when no position fix
      (['restroom', 'platform', 'locker', 'gate', 'food', 'exit'] as CategoryId[])
        .map((c) => {
          const candidates = station.pois.filter((p) => p.category === c && (!hasPosition || Number.isFinite(costOf(p))));
          return hasPosition
            ? candidates.sort((a, b) => costOf(a) - costOf(b))[0]
            : candidates.sort((a, b) => pickL10n(a.name, lang).localeCompare(pickL10n(b.name, lang), lang))[0];
        })
        .filter((p): p is Poi => !!p),
    [station, costOf, hasPosition, lang],
  );
  const recentPois = recent.map((id) => station.pois.find((p) => p.id === id)).filter((p): p is Poi => !!p);
  const onSelect = (p: Poi) => selectPoi(p.id);

  if (q) {
    if (!hits.length && !indexed.length) {
      const inside = world?.insideStation();
      return (
        <div className="px-6 pt-10 text-center">
          <SearchX size={36} strokeWidth={1.8} className="mx-auto" color="var(--sn-color-ink-4)" aria-hidden />
          <p className="sn-row__title mt-3 mb-1">{t('noResults')}</p>
          <p className="sn-sub m-0">{t('noResultsHint')}</p>
          {inside && (
            <Button variant="primary" className="mt-4" onClick={() => choose(inside, q)}>
              {formatStr('searchInside', lang, { station: t(inside.name) })}
            </Button>
          )}
          <Button variant="soft" size="sm" className="mt-4" onClick={() => setQuery('')}>
            {t('clearSearch')}
          </Button>
        </div>
      );
    }
    return (
      <>
        {indexed.length > 0 && <WorldResults hits={indexed} />}
        {hits.length > 0 && (
          <div role="list" aria-label={t(station.meta.name)}>
            {hits.map((h) => (
              <PoiRow key={h.poi.id} poi={h.poi} alias={savedNames[h.poi.id]} cost={costOf(h.poi)} range={h.range} onSelect={onSelect} />
            ))}
          </div>
        )}
      </>
    );
  }
  if (world && !world.state.station_id) return <WorldResults hits={indexed} />;

  const mySpots = savedSpots.length > 0 && (
    <section className="mt-5">
      <h2 className="sn-sec__title px-4">{t('mySpots')}</h2>
      {savedSpots.map((r) =>
        r.poi ? (
          <PoiRow key={r.spot.id} poi={r.poi} alias={r.spot.name} cost={costOf(r.poi)} onSelect={() => openSavedSpot(r.spot.id)} />
        ) : (
          <button key={r.spot.id} type="button" className="sn-row" onClick={() => openSavedSpot(r.spot.id)}>
            <span
              className="flex items-center justify-center rounded-lg flex-none"
              style={{ width: 34, height: 34, background: 'color-mix(in srgb, var(--sn-color-star) 18%, transparent)' }}
              aria-hidden="true"
            >
              <Star size={17} strokeWidth={2.2} fill="var(--sn-color-star)" color="var(--sn-color-star)" />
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
      )}
    </section>
  );

  return (
    <>
      {indexed.length > 0 && <WorldResults hits={indexed} />}
      {/* "here" is only offered as a starting point while there is a position to start from */}
      {pick === 'from' && hasPosition && (
        <button
          type="button"
          className="sn-row"
          onClick={() => useApp.setState({ routeFrom: 'here', pick: null, mode: 'route', detent: 'half', query: '' })}
        >
          <PictoTile tone="route" variant="outlined">
            <WayMark name="origin" size={22} />
          </PictoTile>
          <span className="sn-row__main">
            <span className="sn-row__title">{t('here')}</span>
          </span>
        </button>
      )}
      {pick && (
        <button type="button" className="sn-row" onClick={() => startMapPick(pick)}>
          <PictoTile variant="soft">
            <MapPin size={20} strokeWidth={2.3} aria-hidden />
          </PictoTile>
          <span className="sn-row__main">
            <span className="sn-row__title">{t('pickOnMap')}</span>
          </span>
        </button>
      )}
      {!pick && (
        <ul className="sn-catlist" data-sheet-ignore {...prefetchOnIntent(categorySheet)}>
          {station.categories.length > 0
            ? station.categories.map((c) => (
                <li key={c.id}>
                  <button type="button" className="sn-catlist__item" onClick={() => openCategory(c.id)}>
                    <StaNaviIcon iconId={c.iconId} size={22} />
                    <span className="flex-1 min-w-0 sn-clamp-1">{t(c.label)}</span>
                    <span className="sn-sub sn-sign">{c.count}</span>
                    <ChevronRight size={16} strokeWidth={2.2} aria-hidden className="sn-catlist__chev" />
                  </button>
                </li>
              ))
            : CATEGORY_ORDER.filter((c: CategoryId) => available.has(c)).map((c) => (
                <li key={c}>
                  <button type="button" className="sn-catlist__item" onClick={() => openCategory(c)}>
                    <CategoryIcon category={c} size={22} />
                    <span className="flex-1 min-w-0 sn-clamp-1">{t(CATEGORY_LABEL[c])}</span>
                    <ChevronRight size={16} strokeWidth={2.2} aria-hidden className="sn-catlist__chev" />
                  </button>
                </li>
              ))}
        </ul>
      )}
      {/* choosing where to start: your own places come first */}
      {pick === 'from' && mySpots}
      {recentPois.length > 0 && (
        <section className="mt-5">
          <h2 className="sn-sec__title px-4">
            <span className="inline-flex items-center gap-1.5">
              <History size={13} strokeWidth={2.4} aria-hidden />
              {t('recent')}
            </span>
          </h2>
          {recentPois.slice(0, 4).map((p) => (
            <PoiRow key={p.id} poi={p} alias={savedNames[p.id]} cost={costOf(p)} onSelect={onSelect} />
          ))}
        </section>
      )}
      {pick !== 'from' && mySpots}
      <section className="mt-5">
        <h2 className="sn-sec__title px-4">{t('suggested')}</h2>
        {suggested.map((p) => (
          <PoiRow key={p.id} poi={p} alias={savedNames[p.id]} cost={costOf(p)} onSelect={onSelect} />
        ))}
      </section>
    </>
  );
}
