import { useEffect, useRef, useState } from 'react';
import { chipOf } from '../../domain/taxonomy.ts';
import { Icon } from '../../icons/Icon.tsx';
import { countLabel, useT } from '../../i18n/index.ts';
import { useResults } from '../../state/derived.ts';
import { useApp, type SortKey } from '../../state/store.ts';
import { Chip, IconButton } from '../ui/kit.tsx';
import { SheetTitle } from './CategoriesSheet.tsx';
import { SpotCard } from './SpotCard.tsx';

function useTitle() {
  const { t } = useT();
  const resultsFor = useApp((s) => s.resultsFor);
  if (!resultsFor) return '';
  if (resultsFor.type === 'keyword') return `「${resultsFor.q}」`;
  return t(chipOf(resultsFor.key)?.label ?? { ja: '', en: '' });
}

export function ResultsHeader() {
  const { locale } = useT();
  const { list } = useResults();
  const title = useTitle();
  return (
    <div className="results__head">
      <SheetTitle title={title} onClose={useApp.getState().goHome} />
      <span className="results__count num">{countLabel(list.length, locale)}</span>
    </div>
  );
}

function SortMenu({ sorts, sort }: { sorts: SortKey[]; sort: SortKey }) {
  const { t } = useT();
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const close = (e: PointerEvent) => {
      if (!ref.current?.contains(e.target as Node)) setOpen(false);
    };
    document.addEventListener('pointerdown', close, true);
    return () => document.removeEventListener('pointerdown', close, true);
  }, [open]);
  const label = (s: SortKey) => t(s === 'likes' ? 'sortLikes' : 'sortNear');
  return (
    <div className="sortmenu" ref={ref}>
      <button type="button" className="sortmenu__btn" aria-haspopup="listbox" aria-expanded={open} onClick={() => setOpen((v) => !v)}>
        {label(sort)}
        <Icon name={open ? 'drop_up' : 'drop_down'} size={24} />
      </button>
      {open && (
        <ul className="sortmenu__list" role="listbox">
          {sorts.map((s) => (
            <li key={s}>
              <button
                type="button"
                role="option"
                aria-selected={s === sort}
                data-on={s === sort}
                onClick={() => {
                  useApp.getState().setSort(s);
                  setOpen(false);
                }}
              >
                {label(s)}
              </button>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

export function ResultsBody() {
  const { t } = useT();
  const resultsFor = useApp((s) => s.resultsFor);
  const filters = useApp((s) => s.filters);
  const { all, list, sorts, sort } = useResults();
  const { setFilter, showToast, openDialog } = useApp.getState();
  const isMySpots = resultsFor?.type === 'chip' && resultsFor.key === 'myspot';
  const lockers = all.some((p) => p.category === 'locker');
  const withHours = all.some((p) => p.hours && !p.hours.allDay);

  // Nothing matched at all: say so once, as the design does, and leave the empty state up.
  const emptyKey = resultsFor ? `${resultsFor.type}:${resultsFor.type === 'keyword' ? resultsFor.q : resultsFor.key}` : '';
  useEffect(() => {
    if (emptyKey && !all.length && !isMySpots) showToast(t('noResults'));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [emptyKey]);

  return (
    <div className="results">
      {all.length > 0 && (
        <div className="results__bar" data-sheet-ignore>
          <div className="results__chips">
            <Chip on={filters.zone === 'paid'} check onClick={() => setFilter('zone', filters.zone === 'paid' ? null : 'paid')}>
              {t('insideGates')}
            </Chip>
            <Chip on={filters.zone === 'unpaid'} check onClick={() => setFilter('zone', filters.zone === 'unpaid' ? null : 'unpaid')}>
              {t('outsideGates')}
            </Chip>
            {withHours && (
              <Chip on={filters.early} check onClick={() => setFilter('early', !filters.early)}>
                {t('earlyOpen')}
              </Chip>
            )}
            {lockers && (
              <Chip on={filters.large} check onClick={() => setFilter('large', !filters.large)}>
                {t('largeBay')}
              </Chip>
            )}
          </div>
          {sort && sorts.length > 1 && <SortMenu sorts={sorts} sort={sort} />}
          {sort && sorts.length === 1 && <span className="sortmenu__only">{t(sort === 'likes' ? 'sortLikes' : 'sortNear')}</span>}
        </div>
      )}

      {list.length > 0 ? (
        <ul className="results__list">
          {list.map((p) => (
            <SpotCard
              key={p.id}
              poi={p}
              footer={isMySpots ? <IconButton icon="edit" label={t('rename')} className="spot__edit" onClick={() => openDialog({ kind: 'myspot-rename', poiId: p.id })} /> : undefined}
            />
          ))}
        </ul>
      ) : (
        <div className="empty">
          <Icon name={isMySpots ? 'myspot' : 'search'} size={40} />
          <p className="empty__title">{t(isMySpots ? 'mySpotsEmpty' : all.length ? 'noFilterResults' : 'noResults')}</p>
          <p className="empty__hint">{t(isMySpots ? 'mySpotsEmptyHint' : all.length ? 'noFilterResultsHint' : 'noResultsHint')}</p>
        </div>
      )}
    </div>
  );
}
