import {
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  Compass,
  Navigation,
  Pause,
  Play,
  RotateCcw,
  RouteOff,
  TriangleAlert,
  Wrench,
} from 'lucide-react';
import { useEffect, useRef, useSyncExternalStore, type CSSProperties } from 'react';
import { toast } from 'sonner';
import { formatMetres } from '../../domain/format.ts';
import type { GuidedRoute, RouteStep } from '../../domain/guidance.ts';
import { useT } from '../../i18n/index.ts';
import { useReducedMotion } from '../../lib/useReducedMotion.ts';
import { engineRef } from '../../scene/engineRef.ts';
import { floorOf, ROUTE_COLOR, useActiveRoute } from '../../state/derived.ts';
import {
  DEMO_SPEED_MULTIPLIERS,
  emitNavProgress,
  headingToCameraAzimuth,
  levelAtProgress,
  navState,
  pointAt,
  remainingAtProgress,
  stepIndexAtProgress,
  subscribeNavProgress,
} from '../../state/nav.ts';
import { useApp } from '../../state/store.ts';
import { Button } from '../ui/Button.tsx';
import { IconButton } from '../ui/IconButton.tsx';
import { RerouteNotice } from './RerouteNotice.tsx';
import { StepList } from './StepList.tsx';

function useLiveNavProgress(): number {
  return useSyncExternalStore(
    subscribeNavProgress,
    () => navState.progress,
    () => 0,
  );
}

function jumpToStep(route: GuidedRoute, stepIdx: number) {
  const clamped = Math.max(1, Math.min(stepIdx, route.steps.length - 1));
  navState.easeTarget = route.cumulative[route.steps[clamped].ptRange[0]] ?? 0;
  navState.nudgeX = 0;
  navState.nudgeY = 0;
  useApp.setState({ stepIndex: clamped, playing: false, follow: true });
  emitNavProgress();
}

function replayRoute(route: GuidedRoute) {
  const s = useApp.getState();
  navState.easeTarget = null;
  navState.progress = 0;
  navState.nudgeX = 0;
  navState.nudgeY = 0;
  pointAt(route, 0, navState);
  navState.placed = true;
  engineRef.current?.setRouteProgress(0);
  const firstLevel = route.steps[0]?.levelId ?? s.station.defaultLevelId;
  useApp.setState({ stepIndex: 1, activeLevel: firstLevel, follow: true, playing: true });
  emitNavProgress();
}

export function NavHeader() {
  const { t, locale } = useT();
  const reduced = useReducedMotion();
  const active = useActiveRoute();
  const station = useApp((s) => s.station);
  const stepIndex = useApp((s) => s.stepIndex);
  const playing = useApp((s) => s.playing);
  const demoSpeed = useApp((s) => s.demoSpeed);
  const viewMode = useApp((s) => s.viewMode);
  const headingUp = useApp((s) => s.headingUp);
  const { setPlaying, setDemoSpeed, setHeadingUp, setFollow, endNav } = useApp.getState();
  const liveProgress = useLiveNavProgress();

  if (!active) return null;
  const { steps, cumulative } = active.route;
  const last = steps.length - 1;
  const i = Math.min(stepIndex, last);
  const total = Math.max(0.1, cumulative[cumulative.length - 1] ?? 1);
  const progress = Math.min(total, Math.max(0, liveProgress));
  const { remainingM, remainingS, arrived: progressArrived } = remainingAtProgress(active.route, progress);
  const arrived = i === last || progressArrived;
  const pct = arrived ? 100 : Math.min(100, Math.max(0, (progress / total) * 100));
  const minutes = remainingS < 60 ? 0 : Math.max(1, Math.round(remainingS / 60));
  const eta = new Date(Date.now() + remainingS * 1000);
  const etaText = `${eta.getHours()}:${String(eta.getMinutes()).padStart(2, '0')}`;

  const onScrub = (metres: number) => {
    const d = Math.min(total, Math.max(0, metres));
    navState.easeTarget = null;
    navState.nudgeX = 0;
    navState.nudgeY = 0;
    navState.progress = d;
    pointAt(active.route, d, navState);
    navState.placed = true;
    const engine = engineRef.current;
    engine?.setRouteProgress(d);

    const s = useApp.getState();
    const zOf = (id: string) => floorOf(station, id)?.zM ?? 0;
    const nextStep = stepIndexAtProgress(active.route, d);
    const nextLevel = levelAtProgress(active.route, d, s.viewMode, zOf);
    const doneAtEnd = d >= total - 0.05;
    useApp.setState({
      stepIndex: nextStep,
      activeLevel: nextLevel || s.activeLevel,
      playing: doneAtEnd ? false : s.playing,
    });
    if (engine && s.follow) {
      const useHeadingAz = s.viewMode === '3d' && s.headingUp && navState.hasHeading && !reduced;
      const lookAhead = useHeadingAz ? 6 : 0;
      engine.flyTo({
        x: navState.x + Math.cos(navState.heading) * lookAhead,
        y: navState.y + Math.sin(navState.heading) * lookAhead,
        zM: navState.z,
        ...(useHeadingAz ? { az: headingToCameraAzimuth(navState.heading) } : {}),
      });
    }
    emitNavProgress();
  };

  const toggleCameraHeading = () => {
    const next = !headingUp;
    setHeadingUp(next);
    setFollow(true);
    if (!next) {
      engineRef.current?.resetNorth();
    } else if (viewMode === '3d' && navState.hasHeading && !reduced) {
      const lookAhead = 6;
      engineRef.current?.flyTo({
        x: navState.x + Math.cos(navState.heading) * lookAhead,
        y: navState.y + Math.sin(navState.heading) * lookAhead,
        zM: navState.z,
        az: headingToCameraAzimuth(navState.heading),
      });
    }
  };

  const remainingLabel = arrived
    ? t('arrived')
    : minutes === 0
      ? t('lessThanMin')
      : locale === 'ja'
        ? `${t('remaining')} ${minutes}分`
        : `${minutes} min`;

  return (
    <div className="px-4 pb-3.5">
      <div className="flex items-baseline gap-2.5">
        <span className="sn-bigtime sn-sign" style={{ color: arrived ? 'var(--sn-color-ok)' : undefined }}>
          {remainingLabel}
        </span>
        {!arrived && (
          <span className="sn-sub sn-sign">
            {formatMetres(remainingM)} · {locale === 'ja' ? `${etaText} 着` : `arrive ${etaText}`}
          </span>
        )}
        <span className="sn-sub sn-sign ml-auto">
          {i}/{last}
        </span>
      </div>

      <div
        className="sn-scrubber mt-1.5"
        data-sheet-ignore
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
          aria-valuetext={`${Math.round(progress)}m / ${Math.round(total)}m`}
          onChange={(e) => onScrub(Number(e.target.value))}
        />
      </div>

      <div className="flex items-center gap-2 mt-1.5" data-sheet-ignore>
        <Button variant="danger" onClick={endNav}>
          {t('end')}
        </Button>
        <IconButton
          label={t('prev')}
          variant="soft"
          className="sn-icon-btn--lg"
          disabled={i <= 1}
          style={{ opacity: i <= 1 ? 0.35 : 1 }}
          onClick={() => jumpToStep(active.route, i - 1)}
        >
          <ChevronLeft size={24} strokeWidth={2.4} aria-hidden />
        </IconButton>
        {arrived ? (
          <Button variant="tinted" onClick={() => replayRoute(active.route)}>
            <RotateCcw size={17} strokeWidth={2.4} aria-hidden />
            {t('replay')}
          </Button>
        ) : (
          <Button variant={playing ? 'tinted' : 'soft'} onClick={() => setPlaying(!playing)} aria-pressed={playing}>
            {playing ? (
              <Pause size={17} strokeWidth={2.4} fill="currentColor" aria-hidden />
            ) : (
              <Play size={17} strokeWidth={2.4} fill="currentColor" aria-hidden />
            )}
            {playing ? t('pause') : t('demoWalk')}
          </Button>
        )}
        <Button className="flex-1" disabled={arrived} onClick={() => jumpToStep(active.route, i + 1)}>
          {t('next')}
          <ChevronRight size={20} strokeWidth={2.6} aria-hidden />
        </Button>
      </div>

      <div className="sn-nav-controls mt-2.5" data-sheet-ignore>
        <div className="sn-speed-group" role="radiogroup" aria-label={t('walkSpeed')}>
          {DEMO_SPEED_MULTIPLIERS.map((spd) => {
            const selected = demoSpeed === spd;
            return (
              <button
                key={spd}
                type="button"
                role="radio"
                aria-checked={selected}
                className="sn-speed-btn sn-sign sn-hit"
                data-active={selected}
                onClick={() => setDemoSpeed(spd)}
              >
                {spd}×
              </button>
            );
          })}
        </div>
        {viewMode === '3d' && (
          <button
            type="button"
            className="sn-cam-pill sn-hit"
            data-active={headingUp}
            aria-pressed={headingUp}
            aria-label={`${t('cameraMode')}: ${headingUp ? t('headingUp') : t('northUpShort')}`}
            onClick={toggleCameraHeading}
          >
            {headingUp ? <Navigation size={14} strokeWidth={2.4} aria-hidden /> : <Compass size={14} strokeWidth={2.4} aria-hidden />}
            <span>{headingUp ? t('headingUp') : t('northUpShort')}</span>
          </button>
        )}
      </div>
    </div>
  );
}

export function NavBody() {
  const { t, locale } = useT();
  const reduced = useReducedMotion();
  const active = useActiveRoute();
  const station = useApp((s) => s.station);
  const stepIndex = useApp((s) => s.stepIndex);
  const { rerouteAround, rerouteFromNode, setAllowStairsPreview } = useApp.getState();
  const offRouteTimerRef = useRef<number | null>(null);

  useEffect(() => {
    return () => {
      if (offRouteTimerRef.current != null) window.clearTimeout(offRouteTimerRef.current);
      navState.nudgeX = 0;
      navState.nudgeY = 0;
    };
  }, []);

  if (!active) return null;

  const reroute = (step: RouteStep) => {
    rerouteAround(step.connectorId!, step.fromNodeId);
    toast(locale === 'ja' ? `${step.connectorId} を避けて再検索しました` : `Rerouting around ${step.connectorId}`);
  };

  // Next blockable connector ahead on the active route (preferring elevator first).
  const upcomingSteps = active.route.steps.slice(Math.max(1, stepIndex));
  const nextOutageStep =
    upcomingSteps.find((st) => st.kind === 'elevator' && st.connectorId) ??
    upcomingSteps.find((st) => Boolean(st.connectorId)) ??
    null;

  const findCurrentNodeId = () => {
    const s = useApp.getState();
    const curStep = active.route.steps[Math.min(s.stepIndex, active.route.steps.length - 1)];
    const level = s.activeLevel || curStep?.levelId;
    let bestId = curStep?.fromNodeId ?? station.hereNodeId;
    let bestD = Infinity;
    for (const n of station.graph.nodes) {
      if (level && n.levelId !== level) continue;
      const d = Math.hypot(n.x - navState.x, n.y - navState.y);
      if (d < bestD) {
        bestD = d;
        bestId = n.id;
      }
    }
    return bestId;
  };

  const simulateOutageAhead = () => {
    if (!nextOutageStep?.connectorId) {
      toast(t('noOutageAhead'));
      return;
    }
    const fromNodeId = findCurrentNodeId();
    rerouteAround(nextOutageStep.connectorId, fromNodeId);
    toast(
      locale === 'ja'
        ? `${nextOutageStep.connectorId} の休止を再現しました`
        : `Simulated outage on ${nextOutageStep.connectorId}`,
    );
  };

  const simulateOffRoute = () => {
    if (offRouteTimerRef.current != null) window.clearTimeout(offRouteTimerRef.current);
    const s = useApp.getState();
    const level = s.activeLevel;
    const onPathNodeIds = new Set(active.route.path.hops.flatMap((h) => [h.from.id, h.to.id]));
    const curNodeId = findCurrentNodeId();

    // Pick a nearby walkable node on the same floor that is off the current path (4–28 m away).
    let offNode =
      station.graph.nodes
        .filter((n) => n.levelId === level && n.id !== curNodeId && !onPathNodeIds.has(n.id))
        .map((n) => ({ n, d: Math.hypot(n.x - navState.x, n.y - navState.y) }))
        .filter((x) => x.d >= 4 && x.d <= 32)
        .sort((a, b) => Math.abs(a.d - 10) - Math.abs(b.d - 10))[0]?.n ?? null;

    // Fallback: any nearby node on this floor other than curNodeId.
    if (!offNode) {
      offNode =
        station.graph.nodes
          .filter((n) => n.levelId === level && n.id !== curNodeId)
          .map((n) => ({ n, d: Math.hypot(n.x - navState.x, n.y - navState.y) }))
          .sort((a, b) => Math.abs(a.d - 10) - Math.abs(b.d - 10))[0]?.n ?? null;
    }

    const perp = navState.hasHeading ? navState.heading + Math.PI / 2 : 0;
    navState.nudgeX = offNode ? (offNode.x - navState.x) * 0.65 : Math.cos(perp) * 4.5;
    navState.nudgeY = offNode ? (offNode.y - navState.y) * 0.65 : Math.sin(perp) * 4.5;
    useApp.setState({ playing: false });
    engineRef.current?.flyTo({ x: navState.x + navState.nudgeX, y: navState.y + navState.nudgeY, zM: navState.z });
    toast(t('offRouteDetecting'));

    offRouteTimerRef.current = window.setTimeout(
      () => {
        offRouteTimerRef.current = null;
        navState.nudgeX = 0;
        navState.nudgeY = 0;
        if (useApp.getState().mode !== 'nav') return;
        if (offNode) {
          rerouteFromNode(offNode.id);
        }
        toast(t('offRouteRecalculated'));
      },
      reduced ? 120 : 520,
    );
  };

  return (
    <div className="grid gap-2">
      <div className="px-4 grid gap-2 empty:hidden">
        <RerouteNotice active={active} />
        {active.stairsPreview && (
          <div className="sn-notice sn-notice--warn" role="alert">
            <TriangleAlert size={20} strokeWidth={2.3} aria-hidden />
            <span>
              <b>{t('stairsWarning')}</b>
              <button type="button" className="sn-link block mt-1" onClick={() => setAllowStairsPreview(false)}>
                {t('backToStepFree')}
              </button>
            </span>
          </div>
        )}
      </div>

      <details className="sn-nav-sim" data-sheet-ignore>
        <summary>
          <span className="inline-flex items-center gap-1.5">
            <Wrench size={13} strokeWidth={2.3} aria-hidden />
            {t('demoTools')}
          </span>
          <ChevronDown size={15} strokeWidth={2.4} aria-hidden />
        </summary>
        <div className="sn-nav-sim__actions">
          <Button size="sm" variant="soft" disabled={!nextOutageStep} onClick={simulateOutageAhead}>
            <TriangleAlert size={14} strokeWidth={2.3} aria-hidden />
            {t('simOutageAhead')}
          </Button>
          <Button size="sm" variant="soft" onClick={simulateOffRoute}>
            <RouteOff size={14} strokeWidth={2.3} aria-hidden />
            {t('simOffRoute')}
          </Button>
        </div>
      </details>

      <section>
        <h2 className="sn-sec__title px-4 mt-1">{t('stepList')}</h2>
        <StepList
          steps={active.route.steps}
          current={stepIndex}
          onStep={(i) => jumpToStep(active.route, Math.max(1, i))}
          onReroute={reroute}
          tone={active.tone}
        />
      </section>
    </div>
  );
}
