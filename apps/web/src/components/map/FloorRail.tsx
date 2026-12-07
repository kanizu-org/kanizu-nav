import { LayoutGrid } from 'lucide-react';
import { motion } from 'motion/react';
import { useCallback, useEffect, useMemo, useRef, useState, type SyntheticEvent } from 'react';
import type { Floor } from '../../domain/types.ts';
import { countLabel, useT } from '../../i18n/index.ts';
import { useReducedMotion } from '../../lib/useReducedMotion.ts';
import { useActiveRoute, useCategoryResults, useHasPosition } from '../../state/derived.ts';
import { centeredScrollTop, floorGroups, isScrollableRail, scrollCues, stackedLevels, type FloorGroupKey, type RailScrollCues } from '../../state/floorRail.ts';
import { useApp } from '../../state/store.ts';

/** The thumb of a map control: shared with the 2D / 3D toggle so the two move alike. */
export const RAIL_SPRING = { type: 'spring' as const, stiffness: 520, damping: 36, mass: 0.7 };

const EMPTY_CUES: RailScrollCues = {
  canScrollUp: false,
  canScrollDown: false,
  routeAbove: false,
  routeBelow: false,
  countAbove: 0,
  countBelow: 0,
};

/** Stop wheel/pointer/touch events on the rail from reaching the underlying map canvas. */
const stopMapPropagation = (e: SyntheticEvent) => {
  e.stopPropagation();
};

/**
 * Smart floor switcher: top storey first; the one in view is an ink tag; storeys the route
 * touches carry a route-blue bar; category results are badged per floor. The floor you are
 * standing on is told to screen readers in the label; on the map it is the blue puck. During
 * active navigation the rail collapses to a single active-floor chip (tap to expand) so the map
 * stays unobstructed.
 *
 * On a phone it floats on its own at the right edge; on desktop it is `embedded` in the
 * map control cluster.
 *
 * Up to six storeys every floor renders at natural height. Above six storeys every floor lives
 * in a bounded vertical scroll viewport (`5.5` rows tall so a half-row peek signals scrollability)
 * with top/bottom fade masks, off-screen route/result edge cues, a stacked-floors bracket in 3D
 * Stack mode, and a pinned button to every floor in a grouped grid (`state/floorRail.ts`).
 */
export function FloorRail({ embedded = false }: { embedded?: boolean }) {
  const { t, lang } = useT();
  const reducedMotion = useReducedMotion();
  const station = useApp((s) => s.station);
  const activeLevel = useApp((s) => s.activeLevel);
  const setActiveLevel = useApp((s) => s.setActiveLevel);
  const hereNodeId = useApp((s) => s.hereNodeId);
  const mode = useApp((s) => s.mode);
  const setFollow = useApp((s) => s.setFollow);
  const results = useCategoryResults();
  const active = useActiveRoute();
  const hasPosition = useHasPosition();
  const [navExpanded, setNavExpanded] = useState(false);
  const [gridOpen, setGridOpen] = useState(false);

  // Collapse back to the single floor chip and close the all-floors grid whenever entering/leaving active navigation.
  useEffect(() => {
    setNavExpanded(false);
    setGridOpen(false);
  }, [mode]);

  const hereLevel = useMemo(() => station.nodeCoords[hereNodeId]?.levelId, [station, hereNodeId]);
  const routeLevels = useMemo(() => new Set(active?.route.summary.levels ?? []), [active]);
  const counts = useMemo(() => {
    const m = new Map<string, number>();
    for (const p of results) m.set(p.levelId, (m.get(p.levelId) ?? 0) + 1);
    return m;
  }, [results]);
  const floors = useMemo(() => [...station.floors].sort((a, b) => b.zM - a.zM || b.ordinal - a.ordinal), [station]);
  const viewMode = useApp((s) => s.viewMode);
  const cutawayMode = useApp((s) => s.cutawayMode);
  const activeIndex = Math.max(0, floors.findIndex((f) => f.levelId === activeLevel));
  const scrollable = isScrollableRail(floors.length);
  const stacked = useMemo(
    () => (viewMode === '3d' && cutawayMode === 'stack' ? stackedLevels(floors, activeLevel) : new Set<string>()),
    [viewMode, cutawayMode, floors, activeLevel],
  );

  const listRef = useRef<HTMLDivElement>(null);
  const hasScrolledRef = useRef(false);
  const [cues, setCues] = useState<RailScrollCues>(EMPTY_CUES);

  const collapsedChip = mode === 'nav' && !navExpanded && floors.length > 1;
  const activeFloor = floors.find((f) => f.levelId === activeLevel) ?? floors[0];

  // Reset initial-scroll snap when switching stations or collapsing/expanding the nav chip.
  useEffect(() => {
    hasScrolledRef.current = false;
  }, [station, collapsedChip]);

  const updateScrollCues = useCallback(() => {
    const list = listRef.current;
    if (!list || !scrollable) {
      setCues(EMPTY_CUES);
      return;
    }
    const firstCell = list.querySelector<HTMLElement>('.sn-rail__cell');
    const rowHeight = firstCell?.offsetHeight || (embedded ? 36 : 44);
    const style = getComputedStyle(list);
    const padBlock = (parseFloat(style.paddingTop) || 0) + (parseFloat(style.paddingBottom) || 0);
    const viewportHeight = Math.max(0, list.clientHeight - padBlock);
    const next = scrollCues(floors, list.scrollTop, viewportHeight, rowHeight, routeLevels, counts);
    setCues((prev) =>
      prev.canScrollUp === next.canScrollUp &&
      prev.canScrollDown === next.canScrollDown &&
      prev.routeAbove === next.routeAbove &&
      prev.routeBelow === next.routeBelow &&
      prev.countAbove === next.countAbove &&
      prev.countBelow === next.countBelow
        ? prev
        : next,
    );
  }, [scrollable, embedded, floors, routeLevels, counts]);

  const updateScrollCuesRef = useRef(updateScrollCues);
  updateScrollCuesRef.current = updateScrollCues;

  // Auto-scroll active floor into the centre of the rail viewport when activeLevel/station/nav state changes.
  useEffect(() => {
    if (collapsedChip || !scrollable) return;
    const list = listRef.current;
    if (!list) return;
    const firstCell = list.querySelector<HTMLElement>('.sn-rail__cell');
    const rowHeight = firstCell?.offsetHeight || (embedded ? 36 : 44);
    const style = getComputedStyle(list);
    const padBlock = (parseFloat(style.paddingTop) || 0) + (parseFloat(style.paddingBottom) || 0);
    const viewportHeight = Math.max(0, list.clientHeight - padBlock);
    const target = centeredScrollTop(activeIndex, floors.length, rowHeight, viewportHeight);
    if (!hasScrolledRef.current || reducedMotion) {
      list.scrollTop = target;
    } else {
      list.scrollTo({ top: target, behavior: 'smooth' });
    }
    hasScrolledRef.current = true;
    updateScrollCuesRef.current();
  }, [activeIndex, floors, collapsedChip, scrollable, embedded, reducedMotion]);

  // Keep off-screen cues fresh when route, category counts, or viewport size change without snapping scroll.
  useEffect(() => {
    updateScrollCues();
    if (collapsedChip || !scrollable) return;
    const list = listRef.current;
    if (!list) return;
    const sizes = new ResizeObserver(() => updateScrollCues());
    sizes.observe(list);
    return () => sizes.disconnect();
  }, [collapsedChip, scrollable, updateScrollCues]);

  if (collapsedChip && activeFloor) {
    const onRoute = routeLevels.has(activeFloor.levelId);
    const isHere = hasPosition && activeFloor.levelId === hereLevel;
    return (
      <nav
        className={embedded ? 'sn-rail sn-rail--embedded sn-rail--chip' : 'sn-rail sn-rail--chip sn-material'}
        aria-label={t('floors')}
        data-sn-obstacle={embedded ? undefined : ''}
        onWheel={stopMapPropagation}
        onPointerDown={stopMapPropagation}
        onTouchStart={stopMapPropagation}
        onTouchMove={stopMapPropagation}
      >
        <button
          type="button"
          className="sn-rail__cell sn-sign"
          data-active="true"
          data-here={isHere || undefined}
          aria-expanded={false}
          aria-label={`${t(activeFloor.name)}${isHere ? ` — ${t('youAreHere')}` : ''} — ${t('navExpandFloors')}`}
          onClick={() => setNavExpanded(true)}
        >
          <span className="sn-rail__active-bg" aria-hidden="true" />
          {isHere && <span className="sn-rail__here" aria-hidden="true" />}
          <span className="sn-rail__label">{activeFloor.shortName}</span>
          {onRoute && <span className="sn-rail__route" aria-hidden="true" />}
        </button>
      </nav>
    );
  }

  const pick = (levelId: string) => {
    if (mode === 'nav') {
      setFollow(false);
      setNavExpanded(false);
    }
    setGridOpen(false);
    setActiveLevel(levelId);
  };
  const cell = (f: Floor) => {
    const isActive = f.levelId === activeLevel;
    const count = counts.get(f.levelId);
    const onRoute = routeLevels.has(f.levelId);
    const isHere = hasPosition && f.levelId === hereLevel;
    return (
      <button
        key={f.levelId}
        type="button"
        className="sn-rail__cell sn-sign"
        data-active={isActive}
        data-here={isHere || undefined}
        data-dim={mode === 'category' ? !count : routeLevels.size > 0 && !onRoute}
        data-stacked={scrollable && stacked.has(f.levelId) ? true : undefined}
        aria-pressed={isActive}
        aria-label={`${t(f.name)}${isHere ? ` — ${t('youAreHere')}` : ''}${count ? ` — ${countLabel(count, lang)}` : ''}`}
        onClick={() => pick(f.levelId)}
      >
        {isActive && <motion.span layoutId="floor-rail-active" className="sn-rail__active-bg" transition={RAIL_SPRING} aria-hidden="true" />}
        {isHere && <span className="sn-rail__here" aria-hidden="true" />}
        <span className="sn-rail__label">{f.shortName}</span>
        {onRoute && <span className="sn-rail__route" aria-hidden="true" />}
        {mode === 'category' && !!count && (
          <span className="sn-rail__count sn-sign" aria-hidden="true">
            {count}
          </span>
        )}
      </button>
    );
  };

  if (!scrollable) {
    return (
      <motion.nav
        className={embedded ? 'sn-rail sn-rail--embedded' : 'sn-rail sn-material'}
        aria-label={t('floors')}
        data-sn-obstacle={embedded ? undefined : ''}
        onWheel={stopMapPropagation}
        onPointerDown={stopMapPropagation}
        onTouchStart={stopMapPropagation}
        onTouchMove={stopMapPropagation}
      >
        {floors.map(cell)}
      </motion.nav>
    );
  }

  const showTopCue = cues.routeAbove || (mode === 'category' && cues.countAbove > 0);
  const showBottomCue = cues.routeBelow || (mode === 'category' && cues.countBelow > 0);

  return (
    <motion.nav
      className={embedded ? 'sn-rail sn-rail--embedded sn-rail--scrollable' : 'sn-rail sn-rail--scrollable sn-material'}
      aria-label={t('floors')}
      data-sn-obstacle={embedded ? undefined : ''}
      onWheel={stopMapPropagation}
      onPointerDown={stopMapPropagation}
      onTouchStart={stopMapPropagation}
      onTouchMove={stopMapPropagation}
    >
      <div className="sn-rail__viewport">
        <motion.div
          ref={listRef}
          layoutScroll
          className="sn-rail__list"
          data-fade-top={cues.canScrollUp || undefined}
          data-fade-bottom={cues.canScrollDown || undefined}
          onScroll={updateScrollCues}
        >
          {floors.map(cell)}
        </motion.div>
        {showTopCue && (
          <span className="sn-rail__edge-cue sn-rail__edge-cue--top" aria-hidden="true">
            {cues.routeAbove && <span className="sn-rail__edge-route" />}
            {mode === 'category' && cues.countAbove > 0 && <span className="sn-rail__edge-dot" />}
          </span>
        )}
        {showBottomCue && (
          <span className="sn-rail__edge-cue sn-rail__edge-cue--bottom" aria-hidden="true">
            {cues.routeBelow && <span className="sn-rail__edge-route" />}
            {mode === 'category' && cues.countBelow > 0 && <span className="sn-rail__edge-dot" />}
          </span>
        )}
      </div>
      <span className="sn-rail__divider" aria-hidden="true" />
      <button type="button" className="sn-rail__all" aria-label={t('allFloorsOpen')} aria-expanded={gridOpen} aria-haspopup="dialog" onClick={() => setGridOpen(!gridOpen)}>
        <LayoutGrid size={16} strokeWidth={2.4} aria-hidden />
      </button>
      {gridOpen && (
        <AllFloorsPopover
          floors={floors}
          activeLevel={activeLevel}
          hereLevel={hasPosition ? hereLevel : undefined}
          routeLevels={routeLevels}
          counts={mode === 'category' ? counts : new Map()}
          stacked={stacked}
          onPick={pick}
          onClose={() => setGridOpen(false)}
        />
      )}
    </motion.nav>
  );
}

const GROUP_LABEL: Record<FloorGroupKey, 'floorsGroupAbove' | 'floorsGroupGround' | 'floorsGroupBelow'> = {
  above: 'floorsGroupAbove',
  ground: 'floorsGroupGround',
  below: 'floorsGroupBelow',
};

/** Every floor of a tall station in one grouped grid, one tap from the compact rail. */
function AllFloorsPopover({
  floors,
  activeLevel,
  hereLevel,
  routeLevels,
  counts,
  stacked,
  onPick,
  onClose,
}: {
  floors: Floor[];
  activeLevel: string;
  hereLevel?: string;
  routeLevels: ReadonlySet<string>;
  counts: ReadonlyMap<string, number>;
  stacked: ReadonlySet<string>;
  onPick: (levelId: string) => void;
  onClose: () => void;
}) {
  const { t, lang } = useT();
  const rootRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const onDown = (e: PointerEvent) => {
      const rail = rootRef.current?.parentElement;
      if (rail && !rail.contains(e.target as Node)) onClose();
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose();
    };
    window.addEventListener('pointerdown', onDown, true);
    window.addEventListener('keydown', onKey);
    rootRef.current?.querySelector<HTMLElement>('[aria-current="true"]')?.focus();
    return () => {
      window.removeEventListener('pointerdown', onDown, true);
      window.removeEventListener('keydown', onKey);
    };
  }, [onClose]);
  return (
    <div ref={rootRef} className="sn-floorgrid sn-material" role="dialog" aria-label={t('allFloorsOpen')}>
      {floorGroups(floors).map((group) => (
        <section key={group.key} className="sn-floorgrid__group" aria-label={t(GROUP_LABEL[group.key])}>
          <h3 className="sn-floorgrid__title">{t(GROUP_LABEL[group.key])}</h3>
          <div className="sn-floorgrid__cells">
            {group.floors.map((f) => {
              const count = counts.get(f.levelId);
              const onRoute = routeLevels.has(f.levelId);
              const isHere = f.levelId === hereLevel;
              return (
                <button
                  key={f.levelId}
                  type="button"
                  className="sn-floorgrid__cell sn-sign"
                  aria-current={f.levelId === activeLevel}
                  data-here={isHere || undefined}
                  data-stacked={stacked.has(f.levelId) || undefined}
                  aria-label={`${t(f.name)}${isHere ? ` — ${t('youAreHere')}` : ''}${onRoute ? ` — ${t('onRoute')}` : ''}${count ? ` — ${countLabel(count, lang)}` : ''}${stacked.has(f.levelId) ? ` — ${t('stackedFloors')}` : ''}`}
                  onClick={() => onPick(f.levelId)}
                >
                  {isHere && <span className="sn-rail__here" aria-hidden="true" />}
                  {f.shortName}
                  {onRoute && <span className="sn-rail__route" aria-hidden="true" />}
                  {!!count && (
                    <span className="sn-rail__count sn-sign" aria-hidden="true">
                      {count}
                    </span>
                  )}
                </button>
              );
            })}
          </div>
        </section>
      ))}
    </div>
  );
}
