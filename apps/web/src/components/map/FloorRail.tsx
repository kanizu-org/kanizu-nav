import { motion } from 'motion/react';
import { useEffect, useMemo, useRef, useState } from 'react';
import { countLabel, useT } from '../../i18n/index.ts';
import { useActiveRoute, useCategoryResults, useHasPosition } from '../../state/derived.ts';
import { useApp } from '../../state/store.ts';

/** The thumb of a map control: shared with the 2D / 3D toggle so the two move alike. */
export const RAIL_SPRING = { type: 'spring' as const, stiffness: 520, damping: 36, mass: 0.7 };

/**
 * Smart floor switcher: all floors always visible during browse, collapsing down to a single
 * active-floor chip during active navigation (tap to expand) so the map stays unobstructed.
 */
export function FloorRail({ embedded = false }: { embedded?: boolean }) {
  const { t, locale } = useT();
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

  return (
    <motion.nav
      ref={railRef}
      layoutScroll
      className={embedded ? 'sn-rail sn-rail--embedded' : 'sn-rail sn-material'}
      aria-label={t('floors')}
      data-sn-obstacle={embedded ? undefined : ''}
    >
      {floors.map((f) => {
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
            aria-pressed={isActive}
            aria-label={`${t(f.name)}${isHere ? ` — ${t('youAreHere')}` : ''}${count ? ` — ${countLabel(count, locale)}` : ''}`}
            onClick={() => {
              if (mode === 'nav') {
                setFollow(false);
                setNavExpanded(false);
              }
              setActiveLevel(f.levelId);
            }}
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
      })}
    </motion.nav>
  );
}
