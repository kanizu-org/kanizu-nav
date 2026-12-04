import { useEffect, useRef, useState } from 'react';
import { CompassGlyph, Icon, ModeGlyph } from '../../icons/Icon.tsx';
import { useT } from '../../i18n/index.ts';
import { engineRef } from '../../scene/engineRef.ts';
import { floorOf, floorShort, useHasPosition } from '../../state/derived.ts';
import { useApp } from '../../state/store.ts';

/** `1F ▴` pill; opens the list of every level, top floor first. */
export function FloorPicker({ align = 'left' }: { align?: 'left' | 'right' }) {
  const { t } = useT();
  const station = useApp((s) => s.station);
  const activeLevel = useApp((s) => s.activeLevel);
  const hereNodeId = useApp((s) => s.hereNodeId);
  const hasPosition = useHasPosition();
  const [open, setOpen] = useState(false);
  const ref = useRef<HTMLDivElement>(null);
  const hereLevel = station.graph.nodes.find((n) => n.id === hereNodeId)?.levelId;
  const floors = [...station.floors].sort((a, b) => b.ordinal - a.ordinal);

  useEffect(() => {
    if (!open) return;
    const close = (e: PointerEvent) => {
      if (!ref.current?.contains(e.target as Node)) setOpen(false);
    };
    const key = (e: KeyboardEvent) => {
      if (e.key === 'Escape') setOpen(false);
    };
    document.addEventListener('pointerdown', close, true);
    document.addEventListener('keydown', key);
    return () => {
      document.removeEventListener('pointerdown', close, true);
      document.removeEventListener('keydown', key);
    };
  }, [open]);

  return (
    <div className="floor" ref={ref} data-align={align} data-open={open}>
      {open && (
        <ul className="floorpop" role="listbox" aria-label={t('floorSelect')} data-obstacle>
          {floors.map((f) => {
            const here = hasPosition && f.levelId === hereLevel;
            return (
              <li key={f.levelId}>
                <button
                  type="button"
                  role="option"
                  className="floorpop__item"
                  aria-selected={f.levelId === activeLevel}
                  data-on={f.levelId === activeLevel}
                  data-here={here}
                  title={t(f.name)}
                  onClick={() => {
                    useApp.getState().setActiveLevel(f.levelId);
                    setOpen(false);
                  }}
                >
                  {here && <Icon name="navi" size={16} />}
                  <span className="num">{f.shortName}</span>
                </button>
              </li>
            );
          })}
        </ul>
      )}
      <button type="button" className="floorpill" aria-haspopup="listbox" aria-expanded={open} aria-label={`${t('floorSelect')}: ${floorShort(station, activeLevel)}`} data-obstacle onClick={() => setOpen((v) => !v)}>
        <span className="num">{floorShort(station, activeLevel)}</span>
        <Icon name={open ? 'drop_down' : 'drop_up'} />
      </button>
    </div>
  );
}

function locate() {
  const s = useApp.getState();
  if (!s.positionAvailable) return s.openDialog({ kind: 'no-gps' });
  const here = s.station.graph.nodes.find((n) => n.id === s.hereNodeId);
  if (!here) return;
  s.setActiveLevel(here.levelId);
  engineRef.current?.flyTo({ x: here.x, y: here.y, zM: floorOf(s.station, here.levelId)?.zM ?? here.z, span: Math.min(engineRef.current.getSpan(), 70) });
}

export function CompassButton() {
  const { t } = useT();
  const bearing = useApp((s) => s.bearing);
  return (
    <button type="button" className="fab fab--compass" aria-label={t('northUp')} title={t('northUp')} data-obstacle onClick={() => engineRef.current?.resetNorth()}>
      <span style={{ display: 'grid', transform: `rotate(${(-bearing).toFixed(3)}rad)` }}>
        <CompassGlyph />
      </span>
    </button>
  );
}

export function ModeButton() {
  const { t } = useT();
  const viewMode = useApp((s) => s.viewMode);
  const next = viewMode === '2d' ? '3d' : '2d';
  return (
    <button type="button" className="fab" aria-label={t(next === '3d' ? 'to3d' : 'to2d')} title={t(next === '3d' ? 'to3d' : 'to2d')} data-obstacle onClick={() => useApp.getState().setViewMode(next)}>
      <ModeGlyph mode={next === '3d' ? '3D' : '2D'} />
    </button>
  );
}

export function LocateButton() {
  const { t } = useT();
  const hasPosition = useHasPosition();
  return (
    <button type="button" className="fab fab--locate" data-off={!hasPosition} aria-label={t('locate')} title={t('locate')} data-obstacle onClick={locate}>
      <Icon name={hasPosition ? 'navi_fill' : 'navi'} />
    </button>
  );
}

/** 3D only: how far apart the floors are pulled. */
export function ExplodeSlider() {
  const { t } = useT();
  const explode = useApp((s) => s.explode);
  return (
    <label className="explode" data-obstacle>
      <span className="explode__label">{t('explode')}</span>
      <input
        type="range"
        min={1}
        max={2.2}
        step={0.05}
        value={explode}
        aria-label={t('explode')}
        aria-valuetext={`${explode.toFixed(1)}×`}
        onChange={(e) => useApp.getState().setExplode(Number(e.target.value))}
      />
      <span className="explode__value num">{explode.toFixed(1)}×</span>
    </label>
  );
}

export function ZoomButtons() {
  const { t } = useT();
  return (
    <div className="zoom" data-obstacle>
      <button type="button" aria-label={t('zoomIn')} title={t('zoomIn')} onClick={() => engineRef.current?.zoomBy(1 / 1.5)}>
        <Icon name="plus" />
      </button>
      <button type="button" aria-label={t('zoomOut')} title={t('zoomOut')} onClick={() => engineRef.current?.zoomBy(1.5)}>
        <Icon name="minus" />
      </button>
    </div>
  );
}

/** Phone: compass top-right; floor pill bottom-left; 3D and locate bottom-right, riding the sheet. */
export function MapControlsSp() {
  const viewMode = useApp((s) => s.viewMode);
  return (
    <div className="mapctl">
      <div className="mapctl__tr">
        <CompassButton />
      </div>
      <div className="mapctl__bl">
        {viewMode === '3d' && <ExplodeSlider />}
        <FloorPicker />
      </div>
      <div className="mapctl__br">
        <ModeButton />
        <LocateButton />
      </div>
    </div>
  );
}

/** Desktop: everything bottom-right — mode, locate, zoom, floor. */
export function MapControlsPc() {
  const viewMode = useApp((s) => s.viewMode);
  return (
    <div className="mapctl mapctl--pc">
      <div className="mapctl__tr">
        <CompassButton />
      </div>
      <div className="mapctl__br">
        {viewMode === '3d' && <ExplodeSlider />}
        <ModeButton />
        <LocateButton />
        <ZoomButtons />
        <FloorPicker align="right" />
      </div>
    </div>
  );
}
