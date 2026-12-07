import { ArrowUpDown, Check, CornerUpRight, Ellipsis, Pencil, Trash2, X } from 'lucide-react';
import { useState } from 'react';
import { toast } from 'sonner';
import { isDevBuild } from '../../data/aboutContent.ts';
import type { CategoryId } from '../../domain/types.ts';
import { StaNaviIcon } from '../../icons/stanavi.tsx';
import { countLabel, pickL10n, useT } from '../../i18n/index.ts';
import { CATEGORY_LABEL } from '../../i18n/strings.ts';
import { effectiveSort, sortsFor, useCategoryResults, useCostOf, useHasPosition, useWalkOf } from '../../state/derived.ts';
import { knzRuntime } from '../../wasm/runtime.ts';
import { useApp } from '../../state/store.ts';
import { Button } from '../ui/Button.tsx';
import { Chip } from '../ui/Chip.tsx';
import { IconButton } from '../ui/IconButton.tsx';
import { RowMenu } from '../ui/RowMenu.tsx';
import { HeroCard, PoiRow } from './PoiRow.tsx';

export function CategoryHeader() {
  const { t, lang } = useT();
  const station = useApp((s) => s.station);
  const category = useApp((s) => s.category);
  const resultQuery = useApp((s) => s.resultQuery);
  const filters = useApp((s) => s.filters);
  const storedSort = useApp((s) => s.sort);
  const hasPosition = useHasPosition();
  const { setFilter, setSort, goHome } = useApp.getState();
  const results = useCategoryResults();
  if (!category && !resultQuery) return null;

  const chipMeta =
    category && category !== 'saved'
      ? station.quickChips.find((c) => c.id === category) ?? station.categories.find((c) => c.id === category)
      : undefined;
  const heading = resultQuery
    ? resultQuery
    : category === 'saved'
      ? t('mySpots')
      : chipMeta
        ? t(chipMeta.label)
        : category && category in CATEGORY_LABEL
          ? t(CATEGORY_LABEL[category as CategoryId])
          : (category ?? '');

  const sorts = sortsFor(category, hasPosition);
  const sort = effectiveSort(storedSort, category, hasPosition);
  const sortLabel = { near: t('sortNear'), name: t('sortName'), vacancy: t('sortVacancy') }[sort];
  const hasHours =
    category === 'food' ||
    category === 'shop' ||
    category === 'info' ||
    category === 'cafe' ||
    category === 'convenience' ||
    category === 'souvenir_bento' ||
    category === 'takeout';
  const hasAccess = category === 'restroom';

  return (
    <div className="pb-1.5">
      <div className="flex items-center gap-2 pl-4 pr-2">
        {chipMeta && <StaNaviIcon iconId={chipMeta.iconId} size={24} />}
        <h1 className="sn-h1 flex-1 sn-clamp-1">{heading}</h1>
        <span className="sn-sub sn-sign" aria-live="polite">
          {countLabel(results.length, lang)}
        </span>
        <IconButton label={t('close')} variant="soft" className="sn-icon-btn--sm" onClick={goHome}>
          <X size={18} strokeWidth={2.4} aria-hidden />
        </IconButton>
      </div>
      <div className="sn-chips mt-1" role="group" aria-label={t('filters')} data-sheet-ignore>
        <Chip icon={<ArrowUpDown size={14} strokeWidth={2.4} aria-hidden />} aria-label={`${t('sort')}: ${sortLabel}`} aria-pressed={undefined} disabled={sorts.length < 2} onClick={() => setSort(sorts[(sorts.indexOf(sort) + 1) % sorts.length])}>
          {sortLabel}
        </Chip>
        <Chip active={filters.thisFloor} onClick={() => setFilter('thisFloor', !filters.thisFloor)}>
          {t('onThisFloor')}
        </Chip>
        {/* Vacancy is simulated: a dev-build filter only. */}
        {category === 'locker' && isDevBuild() && (
          <Chip active={filters.vacant} onClick={() => setFilter('vacant', !filters.vacant)}>
            {t('filterVacant')}
          </Chip>
        )}
        {hasHours && (
          <Chip active={filters.open} onClick={() => setFilter('open', !filters.open)}>
            {t('filterOpen')}
          </Chip>
        )}
        {hasAccess && (
          <Chip active={filters.accessible} onClick={() => setFilter('accessible', !filters.accessible)}>
            {t('filterAccessible')}
          </Chip>
        )}
        {station.hasZones && (
          <>
            <Chip active={filters.zone === 'unpaid'} onClick={() => setFilter('zone', filters.zone === 'unpaid' ? null : 'unpaid')}>
              {t('unpaid')}
            </Chip>
            <Chip active={filters.zone === 'paid'} onClick={() => setFilter('zone', filters.zone === 'paid' ? null : 'paid')}>
              {t('paid')}
            </Chip>
          </>
        )}
      </div>
    </div>
  );
}

export function CategoryBody() {
  const { t, lang } = useT();
  const category = useApp((s) => s.category);
  const savedNames = useApp((s) => s.savedNames);
  const filters = useApp((s) => s.filters);
  const profile = useApp((s) => s.profile);
  const hereNodeId = useApp((s) => s.hereNodeId);
  const { selectPoi, planRoute, resetFilters, renameSaved, toggleSaved, restoreSaved, setDetent, setFilter } = useApp.getState();
  const results = useCategoryResults();
  const costOf = useCostOf();
  const walkOf = useWalkOf();
  const hasPosition = useHasPosition();
  const [editingId, setEditingId] = useState<string | null>(null);
  const [draft, setDraft] = useState('');

  if (!results.length) {
    // ADR-05: recovery relaxes the fare zone or the floor, never the accessible / step-free filters.
    const recovery = category !== 'saved' ? knzRuntime.lastRecovery : null;
    return (
      <div className="px-6 pt-8 text-center">
        <p className="sn-row__title mb-3">{category === 'saved' ? t('mySpotsEmpty') : t('noMatchFilters')}</p>
        {recovery && (recovery.other_zone || recovery.other_floors) && (
          <div className="sn-recovery" data-sheet-ignore>
            {recovery.other_zone && (
              <Chip onClick={() => setFilter('zone', recovery.other_zone!.paid === 'paid' ? 'paid' : 'unpaid')}>
                {`${t('noneHere')} · ${t(recovery.other_zone.paid === 'paid' ? 'showInsideGates' : 'showOutsideGates')} (${recovery.other_zone.count})`}
              </Chip>
            )}
            {recovery.other_floors && filters.thisFloor && (
              <Chip onClick={() => setFilter('thisFloor', false)}>{`${t('showOtherFloors')} (${recovery.other_floors.count})`}</Chip>
            )}
          </div>
        )}
        {category !== 'saved' && (
          <Button variant="soft" size="sm" onClick={resetFilters}>
            {t('resetFilters')}
          </Button>
        )}
      </div>
    );
  }

  if (category === 'saved') {
    return (
      <div role="list">
        {results.map((p) => {
          const editing = editingId === p.id;
          const cost = costOf(p);
          const routeDisabled = hasPosition && !Number.isFinite(cost);
          const commit = () => {
            renameSaved(p.id, draft);
            setEditingId(null);
            toast(t('renamedToast'));
          };
          // A slip is one tap to take back: the spot returns to its place in the list (its name is kept).
          const remove = () => {
            const index = useApp.getState().saved.indexOf(p.id);
            toggleSaved(p.id);
            toast(t('removedToast'), { duration: 5000, action: { label: t('undo'), onClick: () => restoreSaved(p.id, index) } });
          };
          return (
            <div key={p.id} className="sn-saved-row">
              {editing ? (
                <div className="px-4 py-2.5 flex items-center gap-2" data-sheet-ignore>
                  <input
                    className="sn-rename-input flex-1"
                    type="text"
                    value={draft}
                    autoFocus
                    placeholder={t('renamePlaceholder')}
                    aria-label={t('rename')}
                    enterKeyHint="done"
                    autoCapitalize="off"
                    autoCorrect="off"
                    onFocus={() => setDetent('full')}
                    onChange={(e) => setDraft(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === 'Enter') commit();
                      if (e.key === 'Escape') setEditingId(null);
                    }}
                  />
                  <IconButton label={t('done')} variant="soft" className="sn-icon-btn--sm" onClick={commit}>
                    <Check size={17} strokeWidth={2.5} color="var(--sn-color-brand)" aria-hidden />
                  </IconButton>
                  <IconButton label={t('cancel')} variant="soft" className="sn-icon-btn--sm" onClick={() => setEditingId(null)}>
                    <X size={17} strokeWidth={2.3} aria-hidden />
                  </IconButton>
                </div>
              ) : (
                <div className="sn-saved-row__inner">
                  <div className="flex-1 min-w-0">
                    <PoiRow poi={p} alias={savedNames[p.id]} cost={cost} inlineTime onSelect={(x) => selectPoi(x.id)} />
                  </div>
                  <div className="sn-saved-row__actions">
                    <button
                      type="button"
                      className="sn-saved-route"
                      disabled={routeDisabled}
                      aria-label={`${t('routeAction')}: ${savedNames[p.id] ?? pickL10n(p.name, lang)}`}
                      onClick={() => planRoute(p.id)}
                    >
                      <CornerUpRight size={15} strokeWidth={2.6} aria-hidden />
                      <span>{t('routeAction')}</span>
                    </button>
                    <RowMenu
                      label={`${t('moreActions')}: ${savedNames[p.id] ?? pickL10n(p.name, lang)}`}
                      items={[
                        {
                          label: t('rename'),
                          icon: <Pencil size={17} strokeWidth={2.2} aria-hidden />,
                          takesFocus: true, // the rename field focuses itself
                          onSelect: () => {
                            setEditingId(p.id);
                            setDraft(savedNames[p.id] ?? pickL10n(p.name, lang));
                          },
                        },
                        { label: t('remove'), icon: <Trash2 size={17} strokeWidth={2.2} aria-hidden />, tone: 'danger', onSelect: remove },
                      ]}
                    >
                      <Ellipsis size={20} strokeWidth={2.4} color="var(--sn-color-ink-2)" aria-hidden />
                    </RowMenu>
                  </div>
                </div>
              )}
            </div>
          );
        })}
      </div>
    );
  }

  // The #1 pick: reachable, on this side of the gates (or a place one crosses gates for), not out of service.
  const hero = hasPosition ? results.find((p) => {
    const w = walkOf(p);
    return !!w && w.rankClass === 0 && !w.outOfService && Number.isFinite(w.costM);
  }) : undefined;
  const reachable = results.some((p) => Number.isFinite(costOf(p)));
  const staff =
    hasPosition && profile === 'stepfree' && !reachable && category && category !== 'saved'
      ? knzRuntime.nearest([category], lang, hereNodeId, profile)?.groups[0]
      : undefined;
  const route = (x: { id: string }) => planRoute(x.id);
  return (
    <div role="list">
      {staff?.step_free_blocked_by_outage && (
        <div className="sn-staff-card" role="status">
          <p className="sn-row__title m-0">{t('stepFreeBlockedTitle')}</p>
          <p className="sn-sub mt-1 mb-2">{t('askStaff')}</p>
          {staff.staff_assistance_pois.slice(0, 2).map((d) => (
            <Chip key={d.poi_id} onClick={() => selectPoi(d.poi_id)}>
              {pickL10n(d.name, lang)}
            </Chip>
          ))}
        </div>
      )}
      {hero && <HeroCard poi={hero} cost={costOf(hero)} onSelect={(x) => selectPoi(x.id)} onRoute={route} />}
      {results
        .filter((p) => p !== hero)
        .map((p) => (
          <PoiRow key={p.id} poi={p} alias={savedNames[p.id]} cost={costOf(p)} onSelect={(x) => selectPoi(x.id)} onRoute={route} />
        ))}
    </div>
  );
}
