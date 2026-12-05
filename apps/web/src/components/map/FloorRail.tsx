import { motion } from 'motion/react';
import { useEffect, useMemo, useRef } from 'react';
import { countLabel, useT } from '../../i18n/index.ts';
import { useActiveRoute, useCategoryResults, useHasPosition } from '../../state/derived.ts';
import { useApp } from '../../state/store.ts';

/** The thumb of a map control: shared with the 2D / 3D toggle so the two move alike. */
export const RAIL_SPRING = { type: 'spring' as const, stiffness: 520, damping: 36, mass: 0.7 };

/**
 * Smart floor switcher: all floors always visible (no dropdown to open), with the two
 * things people ask of it drawn on the rail itself — which floors does my route touch,
 * and where are the results. The floor you are standing on is told to screen readers in
 * the label; on the map it is the blue puck, so the rail does not repeat it.
 *
 * On a phone it floats on its own at the right edge; on desktop it is `embedded` in the
 * map control cluster.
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

  const hereLevel = useMemo(() => station.graph.nodes.find((n) => n.id === hereNodeId)?.levelId, [station, hereNodeId]);
  const routeLevels = useMemo(() => new Set(active?.route.summary.levels ?? []), [active]);
  const counts = useMemo(() => {
    const m = new Map<string, number>();
    for (const p of results) m.set(p.levelId, (m.get(p.levelId) ?? 0) + 1);
    return m;
  }, [results]);
  const floors = useMemo(() => [...station.floors].sort((a, b) => b.zM - a.zM || b.ordinal - a.ordinal), [station]);

  // Every floor is a full 44 px target, so on a short screen the rail scrolls rather than
  // shrinking its cells. Whichever floor is active is kept in view — also when the rail itself
  // changes height: the screen turns, or the desktop cluster makes room for the compass.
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
    // observing reports the current size once, so this also covers a change of floor
    const sizes = new ResizeObserver(keepActiveInView);
    sizes.observe(rail);
    return () => sizes.disconnect();
  }, [activeLevel, floors]);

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
              if (mode === 'nav') setFollow(false);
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
