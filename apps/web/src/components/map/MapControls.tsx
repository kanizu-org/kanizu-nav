import { Layers, LocateFixed, Navigation2 } from 'lucide-react';
import type { Ref } from 'react';
import { useT } from '../../i18n/index.ts';
import { engineRef } from '../../scene/engineRef.ts';
import { floorOf } from '../../state/derived.ts';
import { useApp } from '../../state/store.ts';
import { IconButton } from '../ui/IconButton.tsx';
import { Slider } from '../ui/Slider.tsx';

/** Floating controls that ride on top of the sheet (their transform is driven by the sheet's spring). */
export function MapControls({ ref }: { ref: Ref<HTMLDivElement> }) {
  const { t } = useT();
  const viewMode = useApp((s) => s.viewMode);
  const setViewMode = useApp((s) => s.setViewMode);
  const explode = useApp((s) => s.explode);
  const setExplode = useApp((s) => s.setExplode);
  const bearing = useApp((s) => s.bearing);
  const mode = useApp((s) => s.mode);
  const follow = useApp((s) => s.follow);

  const locate = () => {
    const s = useApp.getState();
    if (s.mode === 'nav') return s.setFollow(true);
    const node = s.station.graph.nodes.find((n) => n.id === s.hereNodeId);
    if (!node) return;
    s.setActiveLevel(node.levelId);
    engineRef.current?.flyTo({ x: node.x, y: node.y, zM: floorOf(s.station, node.levelId)?.zM ?? node.z, span: Math.min(engineRef.current.getSpan(), 80) });
  };

  const northUp = viewMode === '3d' ? Math.abs(bearing + 0.52) < 0.03 : Math.abs(bearing) < 0.03;

  return (
    <div ref={ref} className="sn-ride">
      <div className="sn-ride__left">
        <IconButton
          label={t('northUp')}
          variant="float"
          className="sn-compass"
          data-hidden={northUp}
          tabIndex={northUp ? -1 : 0}
          onClick={() => engineRef.current?.resetNorth()}
        >
          {/* the needle counter-rotates so it always points at true north */}
          <Navigation2 size={20} strokeWidth={2.4} fill="var(--sn-color-dest)" color="var(--sn-color-dest)" style={{ transform: `rotate(${bearing}rad)` }} aria-hidden />
        </IconButton>
        <IconButton label={mode === 'nav' ? t('recenter') : t('locate')} variant="float" onClick={locate}>
          <LocateFixed size={21} strokeWidth={2.2} color={mode === 'nav' && !follow ? 'var(--sn-color-route)' : undefined} aria-hidden />
        </IconButton>
        <div className="flex items-end gap-2.5">
          <div className="sn-viewtoggle" role="radiogroup" aria-label="2D / 3D" data-mode={viewMode}>
            <span className="sn-viewtoggle__thumb" aria-hidden="true" />
            <button type="button" role="radio" aria-checked={viewMode === '2d'} aria-label={t('view2d')} onClick={() => setViewMode('2d')}>
              2D
            </button>
            <button type="button" role="radio" aria-checked={viewMode === '3d'} aria-label={t('view3d')} onClick={() => setViewMode('3d')}>
              3D
            </button>
          </div>
          {viewMode === '3d' && (
            <div className="sn-explode">
              <Layers size={18} strokeWidth={2.2} aria-hidden />
              <Slider value={explode} min={1} max={2.2} step={0.05} onChange={setExplode} label={t('explode')} format={(v) => `${v.toFixed(1)}×`} />
              <span className="sn-explode__value sn-num" aria-hidden="true">
                {explode.toFixed(1)}×
              </span>
            </div>
          )}
        </div>
      </div>
    </div>
  );
}
