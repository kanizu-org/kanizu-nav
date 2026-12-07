import { Layers, Navigation, Navigation2 } from 'lucide-react';
import { motion } from 'motion/react';
import { useEffect, useMemo, useRef, useState, type ReactNode, type Ref } from 'react';
import { useT } from '../../i18n/index.ts';
import { effectiveExplode, EXPLODE_MAX_SHORT, explodeMax, stackStoreys, type CutawayMode } from '../../state/floorRail.ts';
import { isCompassVisible } from '../../state/positionState.ts';
import { useApp } from '../../state/store.ts';
import { knzRuntime } from '../../wasm/runtime.ts';
import { IconButton } from '../ui/IconButton.tsx';
import { Slider } from '../ui/Slider.tsx';
import { FloorRail, RAIL_SPRING } from './FloorRail.tsx';

function useLocate() {
  return () => {
    const s = useApp.getState();
    if (s.mode === 'nav') return s.setFollow(true);
    // No position fix: open the No-position action-choice dialog offering Fix Sheet / quick picks.
    if (!s.positionAvailable) return s.openNoPositionDialog();
    const node = s.station.nodeCoords[s.hereNodeId];
    if (!node) return s.openNoPositionDialog();
    s.setActiveLevel(node.levelId);
    const curSpan = knzRuntime.getView()?.span_m ?? 80;
    knzRuntime.flyTo({ east: node.x, north: node.y, span_m: Math.min(curSpan, 80) });
  };
}

function useNorthUp() {
  const viewMode = useApp((s) => s.viewMode);
  const bearing = useApp((s) => s.bearing);
  return { bearing, northUp: !isCompassVisible(bearing, viewMode) };
}

/**
 * 2D / 3D and the floor layers as one control. In 3D the layers button opens a one-tap
 * `Single floor` / `All floors` switch; the floor spread slider only exists for `All floors`,
 * with a hint when the stack is too tall for the spread asked for. The resting control is a
 * single compact pill.
 */
function ViewControl({ vertical = false }: { vertical?: boolean }) {
  const { t } = useT();
  const viewMode = useApp((s) => s.viewMode);
  const setViewMode = useApp((s) => s.setViewMode);
  const explode = useApp((s) => s.explode);
  const setExplode = useApp((s) => s.setExplode);
  const cutawayMode = useApp((s) => s.cutawayMode);
  const setCutawayMode = useApp((s) => s.setCutawayMode);
  const station = useApp((s) => s.station);
  const activeLevel = useApp((s) => s.activeLevel);
  const [open, setOpen] = useState(false);
  const rootRef = useRef<HTMLDivElement>(null);
  const is3d = viewMode === '3d';
  const stack = cutawayMode === 'stack';
  const storeys = useMemo(() => stackStoreys(station.floors, activeLevel), [station, activeLevel]);
  const drawn = effectiveExplode(explode, cutawayMode, storeys);
  const limit = explodeMax(storeys);
  const layerOptions: { mode: CutawayMode; label: string }[] = [
    { mode: 'single_floor', label: t('singleFloor') },
    { mode: 'stack', label: t('allFloors') },
  ];

  useEffect(() => {
    if (!is3d) setOpen(false);
  }, [is3d]);

  useEffect(() => { setOpen(false); }, [activeLevel]);

  useEffect(() => {
    if (!open) return;
    const onDown = (e: PointerEvent) => {
      if (rootRef.current && !rootRef.current.contains(e.target as Node)) setOpen(false);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') setOpen(false);
    };
    window.addEventListener('pointerdown', onDown, true);
    window.addEventListener('keydown', onKey);
    return () => {
      window.removeEventListener('pointerdown', onDown, true);
      window.removeEventListener('keydown', onKey);
    };
  }, [open]);

  return (
    <div ref={rootRef} className={vertical ? 'sn-viewctl' : 'sn-viewctl sn-material'} data-vertical={vertical} data-open={open}>
      <div className="sn-viewtoggle" role="radiogroup" aria-label={t('viewMode')} data-mode={viewMode}>
        {/* the same spring as the floor rail's thumb: two neighbouring controls, one motion.
            The travel is 100% of the thumb itself — one segment, whatever size the CSS gives it. */}
        <motion.span
          className="sn-viewtoggle__thumb"
          aria-hidden="true"
          initial={false}
          animate={vertical ? { x: '0%', y: is3d ? '100%' : '0%' } : { x: is3d ? '100%' : '0%', y: '0%' }}
          transition={RAIL_SPRING}
        />
        <button type="button" role="radio" aria-checked={!is3d} aria-label={t('view2d')} onClick={() => setViewMode('2d')}>
          2D
        </button>
        <button type="button" role="radio" aria-checked={is3d} aria-label={t('view3d')} onClick={() => setViewMode('3d')}>
          3D
        </button>
      </div>
      {is3d && (
        <button
          type="button"
          className="sn-viewctl__spread"
          aria-expanded={open}
          aria-label={`${t('floorLayers')}: ${stack ? `${t('allFloors')} (${drawn.toFixed(1)}×)` : t('singleFloor')}`}
          onClick={() => setOpen(!open)}
          data-stack={stack}
        >
          <Layers size={17} strokeWidth={2.2} aria-hidden />
          <span className="sn-sign">{stack ? `${drawn.toFixed(1)}×` : t('singleFloor')}</span>
        </button>
      )}
      {is3d && open && (
        <div className="sn-viewctl__pop" data-stack={stack}>
          <div className="sn-layers" role="radiogroup" aria-label={t('floorLayers')}>
            {layerOptions.map((o) => (
              <button key={o.mode} type="button" role="radio" aria-checked={cutawayMode === o.mode} className="sn-layers__opt" onClick={() => { setCutawayMode(o.mode); if (o.mode === 'single_floor') setOpen(false); }}>
                {o.label}
              </button>
            ))}
          </div>
          {stack && (
            <div className="sn-layers__spread">
              <Slider value={Math.min(explode, EXPLODE_MAX_SHORT)} min={1} max={EXPLODE_MAX_SHORT} step={0.05} onChange={setExplode} label={t('explode')} format={(v) => `${v.toFixed(1)}×`} />
              {explode > limit + 0.01 && (
                <span className="sn-layers__hint" role="status">
                  {t('explodeLimited').replace('{n}', String(storeys)).replace('{k}', limit.toFixed(2).replace(/0$/, ''))}
                </span>
              )}
            </div>
          )}
        </div>
      )}
    </div>
  );
}

function useResetNorth() {
  const { t } = useT();
  return () => {
    const s = useApp.getState();
    s.setHeadingUp(false);
    knzRuntime.resetNorth(s.viewMode);
    s.showToast(t('northUpShort'));
  };
}

/**
 * Desktop: every map control in one vertical cluster at the bottom-right —
 * compass (only while the map is turned), floors, 2D / 3D, floor spread, locate.
 */
export function MapCluster() {
  const { t } = useT();
  const mode = useApp((s) => s.mode);
  const follow = useApp((s) => s.follow);
  const { bearing, northUp } = useNorthUp();
  const locate = useLocate();
  const resetNorth = useResetNorth();
  return (
    <div className="sn-cluster sn-material" data-sn-obstacle>
      {!northUp && (
        <button type="button" className="sn-cluster__cell" aria-label={t('northUp')} onClick={resetNorth}>
          {/* the needle counter-rotates so it always points at true north */}
          <Navigation2 size={19} strokeWidth={2.4} fill="var(--sn-color-dest)" color="var(--sn-color-dest)" style={{ transform: `rotate(${bearing}rad)` }} aria-hidden />
        </button>
      )}
      <FloorRail embedded />
      <ViewControl vertical />
      <button type="button" className="sn-cluster__cell" aria-label={mode === 'nav' ? t('recenter') : t('locate')} onClick={locate}>
        <Navigation size={19} strokeWidth={2.2} color={mode === 'nav' && !follow ? 'var(--sn-color-route)' : undefined} aria-hidden />
      </button>
    </div>
  );
}

/**
 * Phone: the controls ride on top of the sheet (their transform is driven by the sheet's spring).
 * `top` heads the left stack, so whatever it holds (the cutaway PiP) rides with it and never overlaps it.
 */
export function MapControls({ ref, top }: { ref: Ref<HTMLDivElement>; top?: ReactNode }) {
  const { t } = useT();
  const mode = useApp((s) => s.mode);
  const follow = useApp((s) => s.follow);
  const { bearing, northUp } = useNorthUp();
  const locate = useLocate();
  const resetNorth = useResetNorth();

  return (
    <div ref={ref} className="sn-ride">
      <div className="sn-ride__left" data-sn-obstacle>
        {top}
        <IconButton label={t('northUp')} variant="float" className="sn-compass" data-hidden={northUp} tabIndex={northUp ? -1 : 0} onClick={resetNorth}>
          {/* the needle counter-rotates so it always points at true north */}
          <Navigation2 size={20} strokeWidth={2.4} fill="var(--sn-color-dest)" color="var(--sn-color-dest)" style={{ transform: `rotate(${bearing}rad)` }} aria-hidden />
        </IconButton>
        <div className="flex items-center gap-2">
          <IconButton label={mode === 'nav' ? t('recenter') : t('locate')} variant="float" onClick={locate}>
            <Navigation size={20} strokeWidth={2.2} color={mode === 'nav' && !follow ? 'var(--sn-color-route)' : undefined} aria-hidden />
          </IconButton>
          <ViewControl />
        </div>
      </div>
    </div>
  );
}
