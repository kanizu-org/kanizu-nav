import { ArrowUpDown, Check, CornerUpRight, Ellipsis, Flag, MapPin, Pencil, Star, Trash2, X } from 'lucide-react';
import { useMemo, useState } from 'react';
import { toast } from 'sonner';
import { isDevBuild } from '../../data/aboutContent.ts';
import { BADGE_LABEL, presentBadges } from '../../data/placeContent.ts';
import type { CategoryId } from '../../domain/types.ts';
import { StaNaviIcon } from '../../icons/stanavi.tsx';
import { countLabel, pickL10n, useT } from '../../i18n/index.ts';
import { CATEGORY_LABEL } from '../../i18n/strings.ts';
import { effectiveSort, sortsFor, useCategoryResults, useCostOf, useHasPosition, useSavedSpots, useWalkOf } from '../../state/derived.ts';
import { MAX_SPOT_NAME_LEN, sanitizeSpotName, type ResolvedMySpot } from '../../state/mySpots.ts';
import { knzRuntime } from '../../wasm/runtime.ts';
import { useApp } from '../../state/store.ts';
import { Button } from '../ui/Button.tsx';
import { Chip } from '../ui/Chip.tsx';
import { IconButton } from '../ui/IconButton.tsx';
import { FloorTag } from '../ui/Pill.tsx';
import { RowMenu } from '../ui/RowMenu.tsx';
import { HeroCard, PoiRow } from './PoiRow.tsx';

function useFilteredSavedSpots(): ResolvedMySpot[] {
  const savedSpots = useSavedSpots();
  const filters = useApp((s) => s.filters);
  const activeLevel = useApp((s) => s.activeLevel);
  return useMemo(() => {
    if (!filters.thisFloor) return savedSpots;
    return savedSpots.filter((r) => r.resolvedLevelId === activeLevel);
  }, [savedSpots, filters.thisFloor, activeLevel]);
}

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
  const filteredSaved = useFilteredSavedSpots();
  const storeProfiles = useApp((s) => s.storeProfiles);
  // Service chips light up only for badges some place in this station carries.
  const badgeChips = useMemo(() => presentBadges(storeProfiles), [storeProfiles]);
  if (!category && !resultQuery) return null;
  const itemCount = category === 'saved' ? filteredSaved.length : results.length;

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
          {countLabel(itemCount, lang)}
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
        {badgeChips.map((badge) => (
          <Chip key={badge} active={filters.badge === badge} onClick={() => setFilter('badge', filters.badge === badge ? null : badge)}>
            {BADGE_LABEL[badge][lang]}
          </Chip>
        ))}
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
  const filters = useApp((s) => s.filters);
  const profile = useApp((s) => s.profile);
  const hereNodeId = useApp((s) => s.hereNodeId);
  const {
    selectPoi,
    openSavedSpot,
    routeToSavedSpot,
    startFromSavedSpot,
    planRoute,
    resetFilters,
    renameMySpot,
    removeMySpot,
    restoreMySpot,
    setDetent,
    setFilter,
  } = useApp.getState();
  const results = useCategoryResults();
  const savedSpots = useFilteredSavedSpots();
  const savedAliasByPoi = useMemo(() => {
    const map: Record<string, string> = {};
    for (const r of savedSpots) {
      if (r.poi) map[r.poi.id] = r.spot.name;
    }
    return map;
  }, [savedSpots]);
  const costOf = useCostOf();
  const walkOf = useWalkOf();
  const hasPosition = useHasPosition();
  const [editingId, setEditingId] = useState<string | null>(null);
  const [draft, setDraft] = useState('');

  if (category === 'saved') {
    if (!savedSpots.length) {
      return (
        <div className="px-6 pt-8 text-center">
          <p className="sn-row__title mb-3">{filters.thisFloor ? t('noMatchFilters') : t('mySpotsEmpty')}</p>
          {filters.thisFloor && (
            <Button variant="soft" size="sm" onClick={resetFilters}>
              {t('resetFilters')}
            </Button>
          )}
        </div>
      );
    }
    return (
      <div role="list">
        {savedSpots.map((r) => {
          const spot = r.spot;
          const poi = r.poi;
          const editing = editingId === spot.id;
          const cost = poi ? costOf(poi) : NaN;
          const routeDisabled = Boolean(poi && hasPosition && !Number.isFinite(cost));
          const commit = () => {
            const clean = sanitizeSpotName(draft);
            if (clean) {
              renameMySpot(spot.id, clean);
              toast(t('renamedToast'));
            }
            setEditingId(null);
          };
          const remove = () => {
            const removed = removeMySpot(spot.id);
            if (removed) {
              toast(t('removedToast'), {
                duration: 5000,
                action: { label: t('undo'), onClick: () => restoreMySpot(removed.spot, removed.index) },
              });
            }
          };
          return (
            <div key={spot.id} className="sn-saved-row">
              {editing ? (
                <div className="px-4 py-2.5 flex items-center gap-2" data-sheet-ignore>
                  <input
                    className="sn-rename-input flex-1"
                    type="text"
                    value={draft}
                    maxLength={MAX_SPOT_NAME_LEN}
                    autoFocus
                    placeholder={t('renamePlaceholder')}
                    aria-label={t('rename')}
                    enterKeyHint="done"
                    autoCapitalize="off"
                    autoCorrect="off"
                    onFocus={() => setDetent('full')}
                    onChange={(e) => setDraft(Array.from(e.target.value).slice(0, MAX_SPOT_NAME_LEN).join(''))}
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
                    {poi ? (
                      <PoiRow poi={poi} alias={spot.name} cost={cost} inlineTime onSelect={() => openSavedSpot(spot.id)} />
                    ) : (
                      <button type="button" className="sn-row" onClick={() => openSavedSpot(spot.id)}>
                        <span
                          className="flex items-center justify-center rounded-lg flex-none"
                          style={{ width: 34, height: 34, background: 'color-mix(in srgb, var(--sn-color-star) 18%, transparent)' }}
                          aria-hidden="true"
                        >
                          {r.isStalePoiFallback ? (
                            <Star size={17} strokeWidth={2.2} fill="var(--sn-color-star)" color="var(--sn-color-star)" />
                          ) : (
                            <MapPin size={17} strokeWidth={2.2} color="var(--sn-color-star)" />
                          )}
                        </span>
                        <span className="sn-row__main">
                          <span className="block sn-row__title truncate">{spot.name}</span>
                          <span className="flex items-center gap-1.5 sn-sub">
                            {r.floorShortName && <FloorTag>{r.floorShortName}</FloorTag>}
                            <span>{t('mapPoint')}</span>
                          </span>
                        </span>
                      </button>
                    )}
                  </div>
                  <div className="sn-saved-row__actions">
                    <button
                      type="button"
                      className="sn-saved-route"
                      disabled={routeDisabled}
                      aria-label={`${t('routeAction')}: ${spot.name}`}
                      onClick={() => routeToSavedSpot(spot.id)}
                    >
                      <CornerUpRight size={15} strokeWidth={2.6} aria-hidden />
                      <span>{t('routeAction')}</span>
                    </button>
                    <RowMenu
                      label={`${t('moreActions')}: ${spot.name}`}
                      items={[
                        {
                          label: t('startHere'),
                          icon: <Flag size={17} strokeWidth={2.2} aria-hidden />,
                          onSelect: () => startFromSavedSpot(spot.id),
                        },
                        {
                          label: t('rename'),
                          icon: <Pencil size={17} strokeWidth={2.2} aria-hidden />,
                          takesFocus: true,
                          onSelect: () => {
                            setEditingId(spot.id);
                            setDraft(spot.name);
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

  if (!results.length) {
    // ADR-05: recovery relaxes the fare zone or the floor, never the accessible / step-free filters.
    const recovery = knzRuntime.lastRecovery;
    return (
      <div className="px-6 pt-8 text-center">
        <p className="sn-row__title mb-3">{t('noMatchFilters')}</p>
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
        <Button variant="soft" size="sm" onClick={resetFilters}>
          {t('resetFilters')}
        </Button>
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
          <PoiRow key={p.id} poi={p} alias={savedAliasByPoi[p.id]} cost={costOf(p)} onSelect={(x) => selectPoi(x.id)} onRoute={route} />
        ))}
    </div>
  );
}
