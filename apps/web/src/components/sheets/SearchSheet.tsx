import { History, LocateFixed, MapPin, SearchX } from 'lucide-react';
import { useMemo } from 'react';
import { searchPois } from '../../domain/search.ts';
import type { CategoryId, Poi } from '../../domain/types.ts';
import { CAT_COLOR, catInk, CategoryIcon } from '../../icons/index.tsx';
import { countLabel, useT } from '../../i18n/index.ts';
import { CATEGORY_LABEL } from '../../i18n/strings.ts';
import { useCostOf } from '../../state/derived.ts';
import { useApp } from '../../state/store.ts';
import { CHIP_ORDER } from '../chrome/CategoryChips.tsx';
import { Button } from '../ui/Button.tsx';
import { PoiRow } from './PoiRow.tsx';

export function SearchHeader() {
  const { t, locale } = useT();
  const pick = useApp((s) => s.pick);
  const query = useApp((s) => s.query);
  const count = useSearchHits().length;
  // One fixed-height line: the result count changes with every keystroke, the layout never does.
  return (
    <div className="px-4 pb-2 h-6 sn-sub flex items-center" aria-live="polite">
      {query.trim() ? countLabel(count, locale) : pick === 'from' ? t('searchFrom') : pick === 'to' ? t('searchTo') : t('categories')}
    </div>
  );
}

function useSearchHits() {
  const station = useApp((s) => s.station);
  const query = useApp((s) => s.query);
  const locale = useApp((s) => s.locale);
  const costOf = useCostOf();
  return useMemo(() => searchPois(station.pois, query, locale, costOf), [station, query, locale, costOf]);
}

export function SearchBody() {
  const { t } = useT();
  const station = useApp((s) => s.station);
  const query = useApp((s) => s.query);
  const pick = useApp((s) => s.pick);
  const saved = useApp((s) => s.saved);
  const savedNames = useApp((s) => s.savedNames);
  const recent = useApp((s) => s.recent);
  const { selectPoi, openCategory, setQuery, startMapPick } = useApp.getState();
  const costOf = useCostOf();
  const hits = useSearchHits();
  const q = query.trim();

  const available = useMemo(() => new Set(station.pois.map((p) => p.category)), [station]);
  const suggested = useMemo(
    () =>
      // one nearest place per kind — a spread of what people usually come here to find
      (['restroom', 'platform', 'locker', 'gate', 'food', 'exit'] as CategoryId[])
        .map((c) => station.pois.filter((p) => p.category === c && Number.isFinite(costOf(p))).sort((a, b) => costOf(a) - costOf(b))[0])
        .filter((p): p is Poi => !!p),
    [station, costOf],
  );
  const savedPois = saved.map((id) => station.pois.find((p) => p.id === id)).filter((p): p is Poi => !!p);
  const recentPois = recent.map((id) => station.pois.find((p) => p.id === id)).filter((p): p is Poi => !!p);
  const onSelect = (p: Poi) => selectPoi(p.id);

  if (q) {
    if (!hits.length)
      return (
        <div className="px-6 pt-10 text-center">
          <SearchX size={36} strokeWidth={1.8} className="mx-auto" color="var(--sn-color-ink-4)" aria-hidden />
          <p className="sn-row__title mt-3 mb-1">{t('noResults')}</p>
          <p className="sn-sub m-0">{t('noResultsHint')}</p>
          <Button variant="soft" size="sm" className="mt-4" onClick={() => setQuery('')}>
            {t('clearSearch')}
          </Button>
        </div>
      );
    return (
      <div role="list">
        {hits.map((h) => (
          <PoiRow key={h.poi.id} poi={h.poi} alias={savedNames[h.poi.id]} cost={costOf(h.poi)} range={h.range} onSelect={onSelect} />
        ))}
      </div>
    );
  }

  return (
    <>
      {pick === 'from' && (
        <button
          type="button"
          className="sn-row"
          onClick={() => useApp.setState({ routeFrom: 'here', pick: null, mode: 'route', detent: 'half', query: '' })}
        >
          <span className="sn-row__icon" style={{ background: 'var(--sn-color-route)' }} aria-hidden="true">
            <LocateFixed size={19} strokeWidth={2.3} />
          </span>
          <span className="sn-row__main">
            <span className="sn-row__title">{t('here')}</span>
          </span>
        </button>
      )}
      {pick && (
        <button type="button" className="sn-row" onClick={() => startMapPick(pick)}>
          <span className="sn-row__icon" style={{ background: 'var(--sn-color-brand)' }} aria-hidden="true">
            <MapPin size={19} strokeWidth={2.3} />
          </span>
          <span className="sn-row__main">
            <span className="sn-row__title">{t('pickOnMap')}</span>
          </span>
        </button>
      )}
      {!pick && (
        <section className="px-4 pt-1">
          <div className="sn-catgrid">
            {CHIP_ORDER.filter((c: CategoryId) => available.has(c)).map((c) => (
              <button key={c} type="button" className="sn-cat" onClick={() => openCategory(c)}>
                <span className="sn-cat__dot" style={{ background: CAT_COLOR[c], color: catInk(c) }}>
                  <CategoryIcon category={c} size={19} />
                </span>
                {t(CATEGORY_LABEL[c])}
              </button>
            ))}
          </div>
        </section>
      )}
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
      {savedPois.length > 0 && (
        <section className="mt-5">
          <h2 className="sn-sec__title px-4">{t('mySpots')}</h2>
          {savedPois.map((p) => (
            <PoiRow key={p.id} poi={p} alias={savedNames[p.id]} cost={costOf(p)} onSelect={onSelect} />
          ))}
        </section>
      )}
      <section className="mt-5">
        <h2 className="sn-sec__title px-4">{t('suggested')}</h2>
        {suggested.map((p) => (
          <PoiRow key={p.id} poi={p} alias={savedNames[p.id]} cost={costOf(p)} onSelect={onSelect} />
        ))}
      </section>
    </>
  );
}
