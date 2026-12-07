import { X } from 'lucide-react';
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
  useSyncExternalStore,
  type PointerEvent as ReactPointerEvent,
} from 'react';
import { useT } from '../../i18n/index.ts';
import { Picto, type PictoName } from '../../icons/picto/index.ts';
import { getRustNavState, subscribeRustNavState } from '../../state/nav.ts';
import { useApp } from '../../state/store.ts';
import { knzRuntime, PIP_READY } from '../../wasm/runtime.ts';
import type { RustConnectorKind, RustPipResponse, RustTransitionState } from '../../wasm/types.ts';

export type PipMode = 'collapsed' | 'expanded' | 'minimized';

const PIP_CORNER_RADIUS_PT = 14;

/** Resolves relative exit door side from `DoorHint` or authored compass bearings. */
export function resolveCabExitSide(
  doorExit?: string | null,
  boardDoorDeg?: number | null,
  exitDoorDeg?: number | null,
): 'front' | 'rear' | 'left' | 'right' | null {
  if (doorExit === 'front' || doorExit === 'rear' || doorExit === 'left' || doorExit === 'right') {
    return doorExit;
  }
  if (typeof boardDoorDeg !== 'number' || typeof exitDoorDeg !== 'number') return null;
  const delta = (((exitDoorDeg - boardDoorDeg) % 360) + 360) % 360;
  if (delta < 45 || delta >= 315) return 'front';
  if (delta >= 135 && delta <= 225) return 'rear';
  if (delta > 45 && delta < 135) return 'right';
  return 'left';
}

export function connectorPictoName(kind: RustConnectorKind, direction: 'up' | 'down'): PictoName {
  switch (kind) {
    case 'elevator':
      return 'elevator';
    case 'escalator':
      return direction === 'down' ? 'escalator-down' : 'escalator-up';
    case 'ramp':
      return 'ramp';
    case 'moving_walkway':
      return 'moving-walk';
    default:
      return 'stairs';
  }
}

function CabDoorSvg({ exitSide }: { exitSide: 'front' | 'rear' | 'left' | 'right' }) {
  return (
    <svg viewBox="0 0 20 20" width={18} height={18} aria-hidden className="sn-pip__door-svg">
      <rect
        x="3"
        y="3"
        width="14"
        height="14"
        rx="2.5"
        fill="none"
        stroke="rgba(255,255,255,0.72)"
        strokeWidth="1.5"
      />
      {/* Entry door reference bar on bottom edge */}
      <line x1="6.5" y1="17" x2="13.5" y2="17" stroke="rgba(255,255,255,0.55)" strokeWidth="2.2" strokeLinecap="round" />
      {exitSide === 'front' && (
        <line x1="6.5" y1="17" x2="13.5" y2="17" stroke="#5b9bff" strokeWidth="2.8" strokeLinecap="round" />
      )}
      {exitSide === 'rear' && (
        <line x1="6.5" y1="3" x2="13.5" y2="3" stroke="#5b9bff" strokeWidth="2.8" strokeLinecap="round" />
      )}
      {exitSide === 'left' && (
        <line x1="3" y1="6.5" x2="3" y2="13.5" stroke="#5b9bff" strokeWidth="2.8" strokeLinecap="round" />
      )}
      {exitSide === 'right' && (
        <line x1="17" y1="6.5" x2="17" y2="13.5" stroke="#5b9bff" strokeWidth="2.8" strokeLinecap="round" />
      )}
    </svg>
  );
}

function notifyObstaclesChanged() {
  if (typeof window !== 'undefined') {
    window.dispatchEvent(new Event('sn:sheet-settle'));
  }
}

/**
 * Bottom-leading chrome overlay matching the GPU live 3D cutaway PiP rect (`PR-F19`).
 *
 * - Collapsed: `148 × 112 px`, Expanded (click to toggle): `260 × 200 px`,
 *   Minimized (swipe left/down or close button): `36 px` tall pill (disables GPU pass).
 * - Tagged with `data-sn-obstacle` so `StationCanvas` includes its rect in `map.set_obstacles`.
 * - Measures its canvas-relative rect and sends `map.set_pip` via `knzRuntime.setPip`.
 * - Draws an opaque fallback card while required 3D floors decode (`!pipReady`).
 * - Shows an elevator cab stop strip + vector door diagram for elevator transitions.
 * - `paused` (phone sheet lifted off peek) hides the card and turns the GPU pass off until it clears.
 */
export function CutawayPipOverlay({
  wide,
  sidebarCollapsed,
  paused = false,
}: {
  wide: boolean;
  sidebarCollapsed: boolean;
  paused?: boolean;
}) {
  const { t } = useT();
  const appMode = useApp((s) => s.mode);
  const mapPick = useApp((s) => s.mapPick);
  const sceneVersion = useApp((s) => s.sceneVersion);
  const rustNav = useSyncExternalStore(subscribeRustNavState, getRustNavState, () => null);

  const transition: RustTransitionState | null =
    appMode === 'nav' && !mapPick ? (rustNav?.transition ?? null) : null;
  const transitionKey = transition
    ? `${transition.transition_index}:${transition.from.level_id}:${transition.to.level_id}`
    : null;

  const [pipMode, setPipMode] = useState<PipMode>('collapsed');
  const [pipReady, setPipReady] = useState(false);
  const [pipResponse, setPipResponse] = useState<RustPipResponse | null>(null);
  const boxRef = useRef<HTMLDivElement>(null);
  const lastKeyRef = useRef<string | null>(null);
  const dragStartRef = useRef<{ x: number; y: number; moved: boolean } | null>(null);
  const suppressClickRef = useRef(false);

  // Track live GPU readiness from ABI v5 FrameOut.pipFlags.
  useEffect(() => {
    return knzRuntime.subscribeFrame((snap) => {
      const ready = (snap.frameOut.pipFlags & PIP_READY) !== 0;
      setPipReady((prev) => (prev === ready ? prev : ready));
    });
  }, []);

  // Re-open automatically when a new vertical transition begins; disable when none active.
  useEffect(() => {
    if (transitionKey !== lastKeyRef.current) {
      lastKeyRef.current = transitionKey;
      if (transitionKey !== null) {
        setPipMode((m) => (m === 'minimized' ? 'collapsed' : m));
      } else {
        setPipResponse(null);
        knzRuntime.setPip({ enabled: false });
        notifyObstaclesChanged();
      }
    }
  }, [transitionKey]);

  const syncPipRect = useCallback(() => {
    if (!transition || pipMode === 'minimized' || paused) {
      knzRuntime.setPip({ enabled: false });
      return;
    }
    const el = boxRef.current;
    const host = knzRuntime.getCanvasContainer();
    if (!el || !host) return;
    const hr = host.getBoundingClientRect();
    const er = el.getBoundingClientRect();
    if (er.width < 1 || er.height < 1 || hr.width < 1 || hr.height < 1) return;
    const rectPt: [number, number, number, number] = [
      er.left - hr.left,
      er.top - hr.top,
      er.right - hr.left,
      er.bottom - hr.top,
    ];
    const reply = knzRuntime.setPip({
      enabled: true,
      rect_pt: rectPt,
      corner_radius_pt: PIP_CORNER_RADIUS_PT,
      expanded: pipMode === 'expanded',
      transition_index: transition.transition_index,
    });
    if (reply) setPipResponse(reply);
  }, [transition, pipMode, paused]);

  useLayoutEffect(() => {
    syncPipRect();
    notifyObstaclesChanged();
  }, [syncPipRect, wide, sidebarCollapsed, sceneVersion, transitionKey, pipMode, paused]);

  useEffect(() => {
    if (!transition || pipMode === 'minimized' || paused) return;
    const el = boxRef.current;
    const onResize = () => syncPipRect();
    window.addEventListener('resize', onResize);
    window.addEventListener('sn:sheet-settle', onResize);
    const ro = typeof ResizeObserver !== 'undefined' && el ? new ResizeObserver(onResize) : null;
    if (ro && el) ro.observe(el);
    return () => {
      window.removeEventListener('resize', onResize);
      window.removeEventListener('sn:sheet-settle', onResize);
      ro?.disconnect();
    };
  }, [transition, pipMode, paused, syncPipRect]);

  useEffect(() => {
    return () => {
      knzRuntime.setPip({ enabled: false });
      notifyObstaclesChanged();
    };
  }, []);

  if (!transition || paused) return null;

  const arrow = transition.direction === 'down' ? '↓' : '↑';
  const routeLabel = `${transition.from.short_name} → ${transition.to.short_name}`;
  const picto = connectorPictoName(transition.kind, transition.direction);
  const isElevator = transition.kind === 'elevator';
  const expanded = pipMode === 'expanded';
  const posClass = wide
    ? sidebarCollapsed
      ? 'sn-pip-anchor sn-pip-anchor--wide-collapsed'
      : 'sn-pip-anchor sn-pip-anchor--wide'
    : 'sn-pip-anchor sn-pip-anchor--narrow';

  if (pipMode === 'minimized') {
    return (
      <div className={posClass}>
        <button
          type="button"
          className="sn-pip-pill sn-material"
          data-sn-obstacle
          onClick={() => setPipMode('collapsed')}
          aria-label={`${routeLabel} ${arrow}`}
        >
          <Picto name={picto} size={15} />
          <span className="sn-pip-pill__label">{routeLabel}</span>
          <span className="sn-pip-pill__arrow">{arrow}</span>
        </button>
      </div>
    );
  }

  const onPointerDown = (e: ReactPointerEvent<HTMLDivElement>) => {
    if ((e.target as HTMLElement).closest('button')) return;
    dragStartRef.current = { x: e.clientX, y: e.clientY, moved: false };
    suppressClickRef.current = false;
  };

  const onPointerMove = (e: ReactPointerEvent<HTMLDivElement>) => {
    const start = dragStartRef.current;
    if (!start) return;
    const dx = e.clientX - start.x;
    const dy = e.clientY - start.y;
    if (Math.abs(dx) > 10 || Math.abs(dy) > 10) {
      start.moved = true;
    }
    if (dx < -36 || dy > 36) {
      dragStartRef.current = null;
      suppressClickRef.current = true;
      setPipMode('minimized');
    }
  };

  const onPointerUp = () => {
    dragStartRef.current = null;
  };

  const onCardClick = () => {
    if (suppressClickRef.current) {
      suppressClickRef.current = false;
      return;
    }
    setPipMode((m) => (m === 'expanded' ? 'collapsed' : 'expanded'));
  };

  const stops =
    pipResponse?.stops && pipResponse.stops.length > 0
      ? pipResponse.stops.map((s) => ({ shortName: s.short_name, levelId: s.level_id, isStop: s.is_stop }))
      : transition.stops.map((s) => ({ shortName: s, levelId: s, isStop: true }));
  const exitSide = resolveCabExitSide(
    transition.door?.exit,
    pipResponse?.board_door_deg,
    pipResponse?.exit_door_deg,
  );
  const doorLabel =
    exitSide === 'front'
      ? t('navDoorFront')
      : exitSide === 'rear'
        ? t('navDoorRear')
        : exitSide === 'left'
          ? t('navDoorLeft')
          : exitSide === 'right'
            ? t('navDoorRight')
            : null;

  return (
    <div className={posClass}>
      <div
        ref={boxRef}
        className={`sn-pip ${expanded ? 'sn-pip--expanded' : 'sn-pip--collapsed'} ${pipReady ? 'sn-pip--live' : 'sn-pip--fallback sn-material'}`}
        data-sn-obstacle
        role="button"
        tabIndex={0}
        aria-expanded={expanded}
        aria-label={`${routeLabel} ${arrow}`}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={onPointerUp}
        onPointerCancel={onPointerUp}
        onClick={onCardClick}
        onKeyDown={(e) => {
          if (e.key === 'Enter' || e.key === ' ') {
            e.preventDefault();
            onCardClick();
          }
        }}
      >
        {!pipReady && (
          <div className="sn-pip__fallback">
            <Picto name={picto} size={expanded ? 28 : 22} />
            <span className="sn-pip__fallback-label">
              {routeLabel} {arrow}
            </span>
          </div>
        )}

        <div className="sn-pip__topbar">
          <span className="sn-pip__badge">
            <Picto name={picto} size={12} />
            <span>
              {routeLabel} {arrow}
            </span>
          </span>
          <button
            type="button"
            className="sn-pip__close"
            aria-label={t('close')}
            onClick={(e) => {
              e.stopPropagation();
              setPipMode('minimized');
            }}
          >
            <X size={12} strokeWidth={2.5} aria-hidden />
          </button>
        </div>

        {isElevator && (
          <div className="sn-pip__elevator">
            <div className="sn-pip__stops">
              {stops.slice(0, expanded ? 6 : 4).map((stop, idx) => {
                const isBoard =
                  stop.levelId === transition.from.level_id || stop.shortName === transition.from.short_name;
                const isExit =
                  stop.levelId === transition.to.level_id || stop.shortName === transition.to.short_name;
                const isObserved =
                  stop.levelId === transition.observed_stop?.level_id ||
                  stop.shortName === transition.observed_stop?.short_name;
                const cls = isExit
                  ? 'sn-pip__stop sn-pip__stop--exit'
                  : isObserved
                    ? 'sn-pip__stop sn-pip__stop--observed'
                    : isBoard
                      ? 'sn-pip__stop sn-pip__stop--board'
                      : stop.isStop
                        ? 'sn-pip__stop'
                        : 'sn-pip__stop sn-pip__stop--pass';
                return (
                  <span key={`${idx}-${stop.levelId}`} className={cls}>
                    {stop.shortName}
                  </span>
                );
              })}
            </div>
            {exitSide && (
              <span className="sn-pip__door" title={doorLabel ?? undefined} aria-label={doorLabel ?? undefined}>
                <CabDoorSvg exitSide={exitSide} />
                {expanded && doorLabel && <span className="sn-pip__door-label">{doorLabel}</span>}
              </span>
            )}
          </div>
        )}
      </div>
    </div>
  );
}
