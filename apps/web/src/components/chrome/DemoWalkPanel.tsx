import { MapPin, Pause, Play, RotateCcw, RouteOff, TriangleAlert } from 'lucide-react';
import { useMemo, useSyncExternalStore, type CSSProperties } from 'react';
import { toast } from 'sonner';
import { formatMetres } from '../../domain/format.ts';
import type { GuidedRoute } from '../../domain/guidance.ts';
import { formatStr, useT } from '../../i18n/index.ts';
import { useReducedMotion } from '../../lib/useReducedMotion.ts';
import { floorOf, ROUTE_COLOR, useActiveRoute, useRouteSet } from '../../state/derived.ts';
import { knzRuntime } from '../../wasm/runtime.ts';
import { resolveVoiceMode } from '../../state/cueDispatcher.ts';
import {
  cancelPendingOffRoute,
  DEMO_SPEED_MULTIPLIERS,
  demoWalkSpeedMps,
  emitNavProgress,
  findNextElevatorOutageStep,
  findOffRouteCandidate,
  getRustNavState,
  headingToCameraAzimuth,
  levelAtProgress,
  navState,
  nearestNodeAtProgress,
  nextNavNowMs,
  pointAt,
  remainingAtProgress,
  resetCueDispatcher,
  scheduleOffRoute,
  setRustNavState,
  stepIndexAtProgress,
  subscribeNavProgress,
  subscribeRustNavState,
  type DemoWalkSpeed,
} from '../../state/nav.ts';
import { startNavTrip, useApp } from '../../state/store.ts';
import { Button } from '../ui/Button.tsx';
import { Segmented } from '../ui/Segmented.tsx';
import { Switch } from '../ui/Switch.tsx';

function useLiveNavProgress(): number {
  return useSyncExternalStore(
    subscribeNavProgress,
    () => navState.progress,
    () => 0,
  );
}

export function replayDemoWalk(route: GuidedRoute) {
  cancelPendingOffRoute();
  const s = useApp.getState();
  navState.easeTarget = null;
  navState.progress = 0;
  pointAt(route, 0, navState);
  navState.placed = true;
  resetCueDispatcher();
  const active = s.activeNavRoute;
  const started = startNavTrip({
    mode: 'live',
    locale: s.lang,
    voice: resolveVoiceMode(s.voicePref),
    profile: active && active !== 'withdrawn' ? active.profile : s.profile,
    demoSpeed: s.demoSpeed,
    nowMs: nextNavNowMs(),
  });
  // Refused: back in the preview, with nothing to walk.
  if (!started) return;
  const walked = navState.route ?? route;
  const scrubbed = knzRuntime.scrubPosition({ progress_m: 0 });
  const latestNav = scrubbed?.nav ?? started.nav;
  if (latestNav) setRustNavState(latestNav);
  const firstLevel = walked.steps[0]?.levelId ?? s.station.defaultLevelId;
  useApp.setState({
    stepIndex: latestNav?.step_index ?? 1,
    activeLevel: firstLevel,
    follow: true,
    navOverview: false,
    playing: true,
  });
  emitNavProgress();
}

/**
 * Discreet Demo Walk Simulator controls housed in MenuDrawer and the Ops popover —
 * keeping the active turn-by-turn NavSheet 100% pure production Apple Maps UI.
 */
export function DemoWalkPanel({ onAction }: { onAction?: () => void }) {
  const { t, lang } = useT();
  const reduced = useReducedMotion();
  const station = useApp((s) => s.station);
  const mode = useApp((s) => s.mode);
  const stepIndex = useApp((s) => s.stepIndex);
  const playing = useApp((s) => s.playing);
  const autoDemoWalk = useApp((s) => s.autoDemoWalk);
  const showDemoControls = useApp((s) => s.showDemoControls);
  const demoSpeed = useApp((s) => s.demoSpeed);
  const profile = useApp((s) => s.profile);
  const hereNodeId = useApp((s) => s.hereNodeId);
  const blocked = useApp((s) => s.blocked);
  const { setPlaying, setAutoDemoWalk, setShowDemoControls, setDemoSpeed, rerouteAround, rerouteFromNode, startMapPick, resetHere } = useApp.getState();
  const active = useActiveRoute();
  const routeSet = useRouteSet();
  const liveProgress = useLiveNavProgress();
  const rustNav = useSyncExternalStore(subscribeRustNavState, getRustNavState, () => null);

  const inNav = mode === 'nav' && Boolean(active) && Boolean(routeSet);
  const total = active ? Math.max(0.1, active.route.cumulative[active.route.cumulative.length - 1] ?? 1) : 1;
  const progress = inNav ? Math.min(total, Math.max(0, rustNav?.progress_m ?? liveProgress)) : 0;
  const { arrived: progressArrived } = active ? remainingAtProgress(active.route, progress) : { arrived: false };
  const arrived = Boolean(
    active && (rustNav ? rustNav.phase.kind === 'arrived' : stepIndex >= active.route.steps.length - 1 || progressArrived),
  );
  const pct = arrived ? 100 : rustNav ? Math.min(100, Math.max(0, rustNav.hud.progress * 100)) : Math.min(100, Math.max(0, (progress / total) * 100));

  const nextOutageStep = useMemo(
    () => (inNav && active ? findNextElevatorOutageStep(active.route, stepIndex) : null),
    [inNav, active, stepIndex],
  );

  const offRouteCandidate = useMemo(() => {
    if (!inNav || !active || !routeSet || arrived) return null;
    return findOffRouteCandidate(station, active.route, progress, routeSet.toNodeId, profile);
  }, [inNav, active, routeSet, arrived, station, progress, profile, blocked]);

  const speedItems = DEMO_SPEED_MULTIPLIERS.map((spd) => {
    const mps = demoWalkSpeedMps(spd).toFixed(1);
    return {
      value: String(spd) as `${DemoWalkSpeed}`,
      label: `${mps} m/s`,
      detail: `${spd}×`,
      ariaLabel: `${t('walkSpeed')} ${spd}× (${mps} m/s)`,
    };
  });

  const onScrub = (metres: number) => {
    if (!active) return;
    cancelPendingOffRoute();
    const d = Math.min(total, Math.max(0, metres));
    navState.easeTarget = null;
    navState.progress = d;
    pointAt(active.route, d, navState);
    navState.placed = true;
    const scrubbed = knzRuntime.scrubPosition({ progress_m: d });
    if (scrubbed?.nav) setRustNavState(scrubbed.nav);

    const s = useApp.getState();
    const zOf = (id: string) => floorOf(station, id)?.zM ?? 0;
    const nextStep = scrubbed?.nav?.step_index ?? stepIndexAtProgress(active.route, d);
    const estLevel = scrubbed?.estimate?.level_id;
    const nextLevel =
      (estLevel ? station.levelAlias[estLevel] ?? estLevel : null) ??
      levelAtProgress(active.route, d, s.viewMode, zOf);
    const doneAtEnd = scrubbed?.nav?.phase.kind === 'arrived' || d >= total - 0.05;
    useApp.setState({
      stepIndex: nextStep,
      ...(s.navOverview ? {} : { activeLevel: nextLevel || s.activeLevel }),
      playing: doneAtEnd ? false : s.playing,
    });
    if (s.follow) {
      const useHeadingAz = s.viewMode === '3d' && s.headingUp && navState.hasHeading && !reduced;
      // Heading-up, the core's nav camera director leads the view (`Rig.shift_y`): follow the traveller itself.
      knzRuntime.flyTo({
        east: navState.x,
        north: navState.y,
        ...(useHeadingAz ? { azimuth_rad: headingToCameraAzimuth(navState.heading) } : {}),
        follow: true,
      });
    }
    emitNavProgress();
  };

  const simulateOutageAhead = () => {
    if (!active || !nextOutageStep?.connectorId) {
      toast(t('noOutageAhead'));
      return;
    }
    const fromNodeId = nearestNodeAtProgress(station, active.route, progress);
    const prevElevators = active.route.summary.connectors
      .filter((c) => c.kind === 'elevator' && c.connectorId)
      .map((c) => c.connectorId!);
    rerouteAround(nextOutageStep.connectorId, fromNodeId, prevElevators);
    onAction?.();
    toast(formatStr('simOutageToast', lang, { id: nextOutageStep.connectorId }));
  };

  const simulateOffRoute = () => {
    if (!active || !routeSet || arrived) return;
    const s = useApp.getState();
    const offNode = findOffRouteCandidate(station, active.route, navState.progress, routeSet.toNodeId, s.profile);
    if (!offNode) return;

    navState.nudgeX = (offNode.x - navState.x) * 0.65;
    navState.nudgeY = (offNode.y - navState.y) * 0.65;
    useApp.setState({ playing: false, navOverview: false });
    onAction?.();
    knzRuntime.flyTo({ east: navState.x + navState.nudgeX, north: navState.y + navState.nudgeY });
    toast(t('offRouteDetecting'));

    scheduleOffRoute(reduced ? 120 : 520, () => {
      if (useApp.getState().mode !== 'nav') return;
      rerouteFromNode(offNode.id, offNode);
      toast(t('offRouteRecalculated'));
    });
  };

  return (
    <div className="sn-demo-sim">
      <p className="sn-sub m-0">{t('demoWalkHint')}</p>

      <div className="sn-opsrow">
        <span className="sn-status-dot" data-tone={autoDemoWalk ? 'ok' : undefined} aria-hidden="true" />
        <span className="flex-1 min-w-0">
          <span className="sn-row__title block">{t('autoDemoWalk')}</span>
          <span className="sn-sub">{t('autoDemoWalkHint')}</span>
        </span>
        <Switch tone="ok" checked={autoDemoWalk} onChange={setAutoDemoWalk} label={t('autoDemoWalk')} />
      </div>

      <div className="sn-opsrow" data-testid="toggle-show-demo-controls">
        <span className="sn-status-dot" data-tone={showDemoControls ? 'ok' : undefined} aria-hidden="true" />
        <span className="flex-1 min-w-0">
          <span className="sn-row__title block">{t('showDemoControls')}</span>
          <span className="sn-sub">{t('showDemoControlsHint')}</span>
        </span>
        <Switch tone="ok" checked={showDemoControls} onChange={setShowDemoControls} label={t('showDemoControls')} />
      </div>

      <div className="sn-demo-sim__speed">
        <div className="sn-demo-sim__label">{t('walkSpeed')}</div>
        <Segmented
          label={t('walkSpeed')}
          value={String(demoSpeed) as `${DemoWalkSpeed}`}
          onChange={(v) => setDemoSpeed(Number(v) as DemoWalkSpeed)}
          items={speedItems}
        />
      </div>

      <div className="sn-demo-sim__row">
        <Button
          size="sm"
          variant="soft"
          className="flex-1"
          onClick={() => {
            startMapPick('teleport');
            onAction?.();
          }}
        >
          <MapPin size={14} strokeWidth={2.3} aria-hidden />
          {t('moveStartPoint')}
        </Button>
        {hereNodeId !== station.hereNodeId && (
          <Button
            size="sm"
            variant="soft"
            onClick={() => {
              resetHere();
              const def = station.nodeCoords[station.hereNodeId];
              if (def) knzRuntime.flyTo({ east: def.x, north: def.y });
              onAction?.();
              toast(t('startPointResetToast'));
            }}
          >
            <RotateCcw size={14} strokeWidth={2.3} aria-hidden />
            {t('resetStartPoint')}
          </Button>
        )}
      </div>

      {inNav && active ? (
        <div className="sn-demo-sim__live">
          <div className="sn-demo-sim__scrubhead">
            <span className="sn-demo-sim__label">{t('routeProgress')}</span>
            <span className="sn-sub sn-sign">
              {formatMetres(arrived ? total : progress)} / {formatMetres(total)}
            </span>
          </div>
          <div
            className="sn-scrubber"
            style={
              {
                '--sn-scrub-pct': `${pct.toFixed(2)}%`,
                '--sn-scrub-color': ROUTE_COLOR[active.tone].css,
              } as CSSProperties
            }
          >
            <div className="sn-scrubber__track" aria-hidden="true">
              <div className="sn-scrubber__fill" />
            </div>
            <input
              type="range"
              className="sn-scrubber__input"
              min={0}
              max={total}
              step={0.1}
              value={arrived ? total : progress}
              aria-label={t('routeProgress')}
              aria-valuetext={`${Math.round(arrived ? total : progress)}m / ${Math.round(total)}m`}
              onChange={(e) => onScrub(Number(e.target.value))}
            />
          </div>

          <div className="sn-demo-sim__row">
            <Button
              size="sm"
              variant={playing ? 'tinted' : 'soft'}
              className="flex-1"
              disabled={arrived}
              onClick={() => setPlaying(!playing)}
            >
              {playing ? (
                <Pause size={15} strokeWidth={2.4} fill="currentColor" aria-hidden />
              ) : (
                <Play size={15} strokeWidth={2.4} fill="currentColor" aria-hidden />
              )}
              {playing ? t('pause') : t('resume')}
            </Button>
            <Button
              size="sm"
              variant="soft"
              className="flex-1"
              onClick={() => {
                replayDemoWalk(active.route);
                onAction?.();
              }}
            >
              <RotateCcw size={15} strokeWidth={2.4} aria-hidden />
              {t('replay')}
            </Button>
          </div>

          <div className="sn-demo-sim__row">
            <Button size="sm" variant="soft" className="flex-1" disabled={!nextOutageStep} onClick={simulateOutageAhead}>
              <TriangleAlert size={14} strokeWidth={2.3} aria-hidden />
              {t('simOutageAhead')}
            </Button>
            <Button size="sm" variant="soft" className="flex-1" disabled={!offRouteCandidate} onClick={simulateOffRoute}>
              <RouteOff size={14} strokeWidth={2.3} aria-hidden />
              {t('simOffRoute')}
            </Button>
          </div>
        </div>
      ) : (
        <p className="sn-sub m-0">{t('demoWalkStartHint')}</p>
      )}

      <p className="sn-sub m-0 sn-demo-sim__keys">{t('demoWalkShortcuts')}</p>
    </div>
  );
}
