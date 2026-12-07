import { ChevronDown, ChevronUp, Ellipsis, LayoutGrid } from 'lucide-react';
import { motion } from 'motion/react';
import { useEffect, useMemo, useRef, useState } from 'react';
import type { Floor } from '../../domain/types.ts';
import { countLabel, useT } from '../../i18n/index.ts';
import { useActiveRoute, useCategoryResults, useHasPosition } from '../../state/derived.ts';
import { floorGroups, offsetRange, offWindow, railEntries, railWindow, stackedLevels, type FloorGroupKey, type OffWindow } from '../../state/floorRail.ts';
import { useApp } from '../../state/store.ts';

/** The thumb of a map control: shared with the 2D / 3D toggle so the two move alike. */
export const RAIL_SPRING = { type: 'spring' as const, stiffness: 520, damping: 36, mass: 0.7 };

/**
 * Smart floor switcher: all floors always visible (no dropdown to open), with the two
 * things people ask of it drawn on the rail itself — which floors does my route touch,
 * and where are the results. The floor you are standing on is told to screen readers in
 * the label; on the map it is the blue puck, so the rail does not repeat it. During active
 * navigation the rail collapses to a single active-floor chip (tap to expand) so the map stays
 * unobstructed; this takes precedence over both the full and the compact rail.
 *
 * On a phone it floats on its own at the right edge; on desktop it is `embedded` in the
 * map control cluster.
 *
 * A tall station (more than seven storeys) gets a compact rail instead: five whole pills
 * around the active floor, steppers that say what is past either end, a `⋯` divider where
 * the window skips storeys, a bracket over the storeys "All floors" stacks, and one tap to
 * every floor in a grouped grid (`state/floorRail.ts`).
 */
export function FloorRail({ embedded = false }: { embedded?: boolean }) {
  const { t, lang } = useT();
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

  // Collapse back to the single floor chip whenever entering or leaving active navigation.
  useEffect(() => {
    setNavExpanded(false);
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
  const [offset, setOffset] = useState(0);
  const [gridOpen, setGridOpen] = useState(false);
  // A new active floor centres the window on it again.
  useEffect(() => setOffset(0), [activeLevel, floors]);
  // Entering or leaving active navigation closes the all-floors grid too.
  useEffect(() => setGridOpen(false), [mode]);
  const win = railWindow(floors.length, activeIndex, offset);
  const [minOffset, maxOffset] = offsetRange(floors.length, activeIndex);
  const stacked = useMemo(
    () => (viewMode === '3d' && cutawayMode === 'stack' ? stackedLevels(floors, activeLevel) : new Set<string>()),
    [viewMode, cutawayMode, floors, activeLevel],
  );

  const railRef = useRef<HTMLElement>(null);
  useEffect(() => {
    const rail = railRef.current;
    if (!rail) return;
    const keepActiveInView = () => {
      const cell = rail.querySelector<HTMLElement>('[data-active="true"]');
      if (!cell || rail.scrollHeight <= rail.clientHeight) return;
      const top = cell.offsetTop - 4;
      const bottom = cell.offsetTop + cell.offsetHeight + 4;
      if (top < rail.scrollTop) rail.scrollTop = top;
      else if (bottom > rail.scrollTop + rail.clientHeight) rail.scrollTop = bottom - rail.clientHeight;
    };
    const sizes = new ResizeObserver(keepActiveInView);
    sizes.observe(rail);
    return () => sizes.disconnect();
  }, [activeLevel, floors, navExpanded]);

  const collapsedChip = mode === 'nav' && !navExpanded && floors.length > 1;
  const activeFloor = floors.find((f) => f.levelId === activeLevel) ?? floors[0];

  if (collapsedChip && activeFloor) {
    const onRoute = routeLevels.has(activeFloor.levelId);
    return (
      <nav
        ref={railRef}
        className={embedded ? 'sn-rail sn-rail--embedded sn-rail--chip' : 'sn-rail sn-rail--chip sn-material'}
        aria-label={t('floors')}
        data-sn-obstacle={embedded ? undefined : ''}
      >
        <button
          type="button"
          className="sn-rail__cell sn-sign"
          data-active="true"
          aria-expanded={false}
          aria-label={`${t(activeFloor.name)} — ${t('navExpandFloors')}`}
          onClick={() => setNavExpanded(true)}
        >
          <span className="sn-rail__active-bg" aria-hidden="true" />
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
        data-dim={mode === 'category' ? !count : routeLevels.size > 0 && !onRoute}
        data-stacked={win.compact && stacked.has(f.levelId) ? true : undefined}
        aria-pressed={isActive}
        aria-label={`${t(f.name)}${isHere ? ` — ${t('youAreHere')}` : ''}${count ? ` — ${countLabel(count, lang)}` : ''}`}
        onClick={() => pick(f.levelId)}
      >
        {isActive && <motion.span layoutId="floor-rail-active" className="sn-rail__active-bg" transition={RAIL_SPRING} aria-hidden="true" />}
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

  if (!win.compact) {
    return (
      <motion.nav
        ref={railRef}
        layoutScroll
        className={embedded ? 'sn-rail sn-rail--embedded' : 'sn-rail sn-material'}
        aria-label={t('floors')}
        data-sn-obstacle={embedded ? undefined : ''}
      >
        {floors.map(cell)}
      </motion.nav>
    );
  }

  const past = offWindow(floors, win, routeLevels, counts);
  const stepper = (dir: 'up' | 'down', what: OffWindow) => {
    const disabled = dir === 'up' ? offset <= minOffset : offset >= maxOffset;
    const label = `${t(dir === 'up' ? 'floorsAbove' : 'floorsBelow')} (${what.floors})${what.route ? ` — ${t('onRoute')}` : ''}${
      mode === 'category' && what.count ? ` — ${countLabel(what.count, lang)}` : ''
    }`;
    return (
      <button
        type="button"
        className="sn-rail__step"
        data-dir={dir}
        disabled={disabled}
        aria-label={label}
        onClick={() => setOffset((o) => Math.min(maxOffset, Math.max(minOffset, o + (dir === 'up' ? -1 : 1))))}
      >
        {dir === 'up' ? <ChevronUp size={16} strokeWidth={2.6} aria-hidden /> : <ChevronDown size={16} strokeWidth={2.6} aria-hidden />}
        {what.route && <span className="sn-rail__step-route" aria-hidden="true" />}
        {mode === 'category' && what.count > 0 && (
          <span className="sn-rail__count sn-sign" aria-hidden="true">
            {what.count}
          </span>
        )}
      </button>
    );
  };

  return (
    <motion.nav
      ref={railRef}
      className={embedded ? 'sn-rail sn-rail--embedded sn-rail--compact' : 'sn-rail sn-rail--compact sn-material'}
      aria-label={t('floors')}
      data-sn-obstacle={embedded ? undefined : ''}
    >
      {stepper('up', past.above)}
      {railEntries(floors, win).map((entry) =>
        entry.kind === 'floor' ? (
          cell(floors[entry.index])
        ) : (
          <span
            key={`gap-${floors[entry.above].levelId}`}
            className="sn-rail__gap"
            role="separator"
            aria-label={t('floorsGap').replace('{a}', floors[entry.above].shortName).replace('{b}', floors[entry.below].shortName)}
          >
            <Ellipsis size={14} strokeWidth={2.6} aria-hidden />
          </span>
        ),
      )}
      {stepper('down', past.below)}
      <button type="button" className="sn-rail__all" aria-label={t('allFloorsOpen')} aria-expanded={gridOpen} aria-haspopup="dialog" onClick={() => setGridOpen(!gridOpen)}>
        <LayoutGrid size={16} strokeWidth={2.4} aria-hidden />
      </button>
      {gridOpen && (
        <AllFloorsPopover
          floors={floors}
          activeLevel={activeLevel}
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
  routeLevels,
  counts,
  stacked,
  onPick,
  onClose,
}: {
  floors: Floor[];
  activeLevel: string;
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
              return (
                <button
                  key={f.levelId}
                  type="button"
                  className="sn-floorgrid__cell sn-sign"
                  aria-current={f.levelId === activeLevel}
                  data-stacked={stacked.has(f.levelId) || undefined}
                  aria-label={`${t(f.name)}${onRoute ? ` — ${t('onRoute')}` : ''}${count ? ` — ${countLabel(count, lang)}` : ''}${stacked.has(f.levelId) ? ` — ${t('stackedFloors')}` : ''}`}
                  onClick={() => onPick(f.levelId)}
                >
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
