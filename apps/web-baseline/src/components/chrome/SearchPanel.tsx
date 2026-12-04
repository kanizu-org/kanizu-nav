import { useMemo } from 'react';
import { zoneLabel } from '../../domain/format.ts';
import { normalize, searchPois } from '../../domain/search.ts';
import { CHIP_GROUPS, MYSPOT_CHIP, SIGHTS_CHIP, type Chip as CategoryChip } from '../../domain/taxonomy.ts';
import { Icon } from '../../icons/Icon.tsx';
import { useT } from '../../i18n/index.ts';
import { floorShort, spotName, useCostOf, useHasPosition } from '../../state/derived.ts';
import { useApp } from '../../state/store.ts';
import { Button, Highlight } from '../ui/kit.tsx';
import { SpotTile } from '../sheets/SpotCard.tsx';

const KEYWORDS: CategoryChip[] = [SIGHTS_CHIP, ...CHIP_GROUPS.flatMap((g) => g.chips)].filter((c) => !/-other$/.test(c.key));

/** Suggestions under the focused search field: matching categories first, then places. */
export function SearchPanel() {
  const { t, locale } = useT();
  const station = useApp((s) => s.station);
  const query = useApp((s) => s.query);
  const pick = useApp((s) => s.pick);
  const saved = useApp((s) => s.saved);
  const savedNames = useApp((s) => s.savedNames);
  const costOf = useCostOf();
  const hasPosition = useHasPosition();
  const showSaved = useApp((s) => s.searchSaved);
  const { showResults, selectPoi, openCategories, setEndpoint, startMapPick, openDialog, setSearchSaved } = useApp.getState();

  const q = normalize(query);
  const keywords = useMemo(
    () => (q && !pick ? KEYWORDS.filter((c) => normalize(c.label.ja).includes(q) || normalize(c.label.en).includes(q)).slice(0, 4) : []),
    [q, pick],
  );
  const hits = useMemo(() => searchPois(station.pois, query, locale, costOf).slice(0, 12), [station, query, locale, costOf]);
  const savedPois = useMemo(() => saved.map((id) => station.pois.find((p) => p.id === id)).filter((p) => !!p), [saved, station]);
  const rows = q ? hits.map((h) => ({ poi: h.poi, range: h.range })) : showSaved ? savedPois.map((poi) => ({ poi, range: null })) : [];

  return (
    <div className="searchpanel" data-sheet-ignore>
      <div className="searchpanel__chips">
        {pick ? (
          <>
            <Button
              variant="secondary"
              size="s"
              icon="navi_fill"
              className="btn--here"
              onClick={() => (hasPosition ? setEndpoint(pick, 'here') : openDialog({ kind: 'no-gps', which: pick }))}
            >
              {t('here')}
            </Button>
            <Button variant="secondary" size="s" onClick={() => startMapPick(pick)}>
              {t('pickOnMap')}
            </Button>
            <Button variant="secondary" size="s" icon="myspot_fill" className="btn--myspot" aria-pressed={showSaved} onClick={() => setSearchSaved(!showSaved)}>
              {t(MYSPOT_CHIP.label)}
            </Button>
          </>
        ) : (
          <>
            <Button variant="secondary" size="s" icon="category" onClick={openCategories}>
              {t('categoryList')}
            </Button>
            <Button variant="secondary" size="s" icon="myspot_fill" className="btn--myspot" onClick={() => showResults({ type: 'chip', key: 'myspot' })}>
              {t(MYSPOT_CHIP.label)}
            </Button>
          </>
        )}
      </div>

      <ul className="suggest">
        {keywords.map((c) => (
          <li key={c.key}>
            <button type="button" className="suggest__row" onClick={() => showResults({ type: 'chip', key: c.key })}>
              <span className="suggest__icon">
                <Icon name="search" />
              </span>
              <span className="suggest__text">
                <span className="suggest__name">{t(c.label)}</span>
              </span>
              <Icon name="arrow_insert" size={20} className="suggest__go" />
            </button>
          </li>
        ))}
        {rows.map(({ poi, range }) => (
          <li key={poi.id}>
            <button type="button" className="suggest__row" onClick={() => selectPoi(poi.id)}>
              <SpotTile poi={poi} />
              <span className="suggest__text">
                <span className="suggest__name">{range ? <Highlight text={poi.name[locale]} range={range} /> : spotName(poi, savedNames, locale)}</span>
                <span className="suggest__sub">
                  {floorShort(station, poi.levelId)} {t(zoneLabel(poi))} · {t(poi.kind)}
                </span>
              </span>
            </button>
          </li>
        ))}
      </ul>
      {q && !keywords.length && !hits.length && <p className="searchpanel__empty">{t('noResults')}</p>}
      {!q && showSaved && !savedPois.length && <p className="searchpanel__empty">{t('mySpotsEmpty')}</p>}
    </div>
  );
}
