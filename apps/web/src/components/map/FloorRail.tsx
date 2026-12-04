import { motion } from 'motion/react';
import { useMemo } from 'react';
import { countLabel, useT } from '../../i18n/index.ts';
import { useActiveRoute, useCategoryResults } from '../../state/derived.ts';
import { useApp } from '../../state/store.ts';

const RAIL_SPRING = { type: 'spring' as const, stiffness: 520, damping: 36, mass: 0.7 };

/**
 * Smart floor switcher: all floors always visible (no dropdown to open), with the three
 * things people actually ask of it drawn on the rail itself — which floor am I on,
 * which floors does my route touch, and where are the results.
 */
export function FloorRail() {
  const { t, locale } = useT();
  const station = useApp((s) => s.station);
  const activeLevel = useApp((s) => s.activeLevel);
  const setActiveLevel = useApp((s) => s.setActiveLevel);
  const hereNodeId = useApp((s) => s.hereNodeId);
  const mode = useApp((s) => s.mode);
  const setFollow = useApp((s) => s.setFollow);
  const results = useCategoryResults();
  const active = useActiveRoute();

  const hereLevel = useMemo(() => station.graph.nodes.find((n) => n.id === hereNodeId)?.levelId, [station, hereNodeId]);
  const routeLevels = useMemo(() => new Set(active?.route.summary.levels ?? []), [active]);
  const counts = useMemo(() => {
    const m = new Map<string, number>();
    for (const p of results) m.set(p.levelId, (m.get(p.levelId) ?? 0) + 1);
    return m;
  }, [results]);
  const floors = useMemo(() => [...station.floors].sort((a, b) => b.zM - a.zM || b.ordinal - a.ordinal), [station]);

  return (
    <nav className="sn-rail sn-material" aria-label={t('floors')}>
      {floors.map((f) => {
        const isActive = f.levelId === activeLevel;
        const count = counts.get(f.levelId);
        const onRoute = routeLevels.has(f.levelId);
        return (
          <button
            key={f.levelId}
            type="button"
            className="sn-rail__cell sn-num"
            data-active={isActive}
            data-dim={mode === 'category' ? !count : routeLevels.size > 0 && !onRoute}
            aria-pressed={isActive}
            aria-label={`${t(f.name)}${f.levelId === hereLevel ? ` — ${t('youAreHere')}` : ''}${count ? ` — ${countLabel(count, locale)}` : ''}`}
            onClick={() => {
              if (mode === 'nav') setFollow(false);
              setActiveLevel(f.levelId);
            }}
          >
            {isActive && <motion.span layoutId="floor-rail-active" className="sn-rail__active-bg" transition={RAIL_SPRING} aria-hidden="true" />}
            <span className="sn-rail__label">{f.shortName}</span>
            {f.levelId === hereLevel && !onRoute && <span className="sn-rail__here" aria-hidden="true" />}
            {onRoute && <span className="sn-rail__route" aria-hidden="true" />}
            {mode === 'category' && !!count && (
              <span className="sn-rail__count sn-num" aria-hidden="true">
                {count}
              </span>
            )}
          </button>
        );
      })}
    </nav>
  );
}
