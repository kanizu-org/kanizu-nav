import {
  Check,
  ChevronLeft,
  ChevronRight,
  Clock,
  Crosshair,
  Flag,
  Map as MapIcon,
  Navigation,
  Pause,
  PhoneCall,
  Play,
  SlidersHorizontal,
  Star,
  TriangleAlert,
} from 'lucide-react';
import { useMemo, useSyncExternalStore, type CSSProperties } from 'react';
import { toast } from 'sonner';
import { BADGE_LABEL, storeSections } from '../../data/placeContent.ts';
import { matchStoreProfile } from '../../data/storePages.ts';
import { formatMetres } from '../../domain/format.ts';
import type { GuidedRoute, RouteStep } from '../../domain/guidance.ts';
import type { RouteProfile } from '../../domain/types.ts';
import { formatStr, pickL10n, secondaryJa, useT } from '../../i18n/index.ts';
import { PROFILE_SHORT } from '../../i18n/strings.ts';
import { floorShort, mapPinName, ROUTE_COLOR, useActiveRoute, useSavedSpots } from '../../state/derived.ts';
import { shouldShowDemoControls } from '../../state/devTools.ts';
import { MY_SPOTS_LIMIT_MESSAGE } from '../../state/mySpots.ts';
import { derivePositionStatus } from '../../state/positionState.ts';
import {
  cancelPendingOffRoute,
  emitNavProgress,
  getRustNavState,
  levelAtProgress,
  navState,
  pointAt,
  setRustNavState,
  stepIndexAtProgress,
  subscribeNavProgress,
  subscribeRustNavState,
} from '../../state/nav.ts';
import { clock } from '../../lib/clock.ts';
import { useApp } from '../../state/store.ts';
import { knzRuntime } from '../../wasm/runtime.ts';
import type { RustConnectorKind, RustNavPrompt, RustStripSegment } from '../../wasm/types.ts';
import { Button } from '../ui/Button.tsx';
import { FloorTag, Pill } from '../ui/Pill.tsx';
import { RerouteNotice } from './RerouteNotice.tsx';
import { StepList } from './StepList.tsx';
import { useStoreHeroSrc } from './useStoreHero.ts';

function useRustNav() {
  return useSyncExternalStore(subscribeRustNavState, getRustNavState, () => null);
}

function jumpToStep(route: GuidedRoute, stepIdx: number) {
  cancelPendingOffRoute();
  const clamped = Math.max(1, Math.min(stepIdx, route.steps.length - 1));
  navState.easeTarget = route.cumulative[route.steps[clamped].ptRange[0]] ?? 0;
  useApp.setState({ stepIndex: clamped, playing: false, follow: true, navOverview: false });
  emitNavProgress();
}

function connectorGlyph(kind?: RustConnectorKind): string {
  switch (kind) {
    case 'elevator':
      return '⇅';
    case 'escalator':
      return '↗';
    case 'stairs':
      return '▤';
    case 'ramp':
      return '⟋';
    case 'moving_walkway':
      return '→';
    default:
      return '·';
  }
}

function useLiveNavProgress(): number {
  return useSyncExternalStore(
    subscribeNavProgress,
    () => navState.progress,
    () => 0,
  );
}

function TripStrip({
  segments,
  stripAt,
  toneCss,
  showProgress,
  onPeekFloor,
}: {
  segments: RustStripSegment[];
  stripAt: number;
  toneCss: string;
  showProgress: boolean;
  onPeekFloor: (index: number, levelId: string) => void;
}) {
  const { t } = useT();
  const pct = Math.min(100, Math.max(0, stripAt * 100));
  if (segments.length === 0) {
    if (!showProgress) return null;
    return (
      <div
        className="sn-nav-progress mt-2"
        role="progressbar"
        aria-label={t('routeProgress')}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={Math.round(pct)}
        data-testid="nav-progress-bar"
      >
        <div className="sn-nav-progress__fill" style={{ width: `${pct.toFixed(1)}%`, background: toneCss }} />
      </div>
    );
  }
  if (!showProgress && segments.length <= 1) {
    return null;
  }
  return (
    <div
      className="sn-strip mt-2"
      role="group"
      aria-label={t('routeProgress')}
      data-sheet-ignore
    >
      {showProgress && (
        <div className="sn-strip__track" data-testid="nav-progress-bar">
          <div className="sn-strip__fill" style={{ width: `${pct.toFixed(1)}%`, background: toneCss }} />
          <span className="sn-strip__dot" style={{ left: `${pct.toFixed(1)}%`, background: toneCss }} aria-hidden="true" />
        </div>
      )}
      <div className="sn-strip__legs">
        {segments.map((seg, idx) => (
          <div key={`${seg.level_id}-${idx}`} className="sn-strip__leg" style={{ flexGrow: Math.max(0.15, seg.share) }}>
            <button
              type="button"
              className="sn-strip__chip sn-sign"
              onClick={() => onPeekFloor(idx, seg.level_id)}
            >
              {seg.short_name}
            </button>
            {idx + 1 < segments.length && (
              <span className="sn-strip__joint" aria-hidden="true">
                {connectorGlyph(seg.connector)}
              </span>
            )}
          </div>
        ))}
        <Flag size={13} strokeWidth={2.4} className="sn-strip__flag" aria-hidden />
      </div>
    </div>
  );
}

/** `blocked`: the core withdrew the route (ADR-05) and the prompt stands for the whole trip. */
function NavPromptCard({ prompt, blocked = false }: { prompt: RustNavPrompt; blocked?: boolean }) {
  const { t, lang } = useT();
  const {
    acceptNavReroute,
    declineNavReroute,
    confirmNavFloor,
    confirmNavArrival,
    setMidTripProfile,
    openFixModal,
    endNav,
  } = useApp.getState();

  switch (prompt.kind) {
    case 'reroute_offer': {
      const mins = Math.max(1, Math.round(Math.abs(prompt.delta_s) / 60));
      const sign = prompt.delta_s >= 0 ? '+' : '-';
      return (
        <div className="sn-nav-prompt" data-tone="attention" role="alert" data-sheet-ignore>
          <div className="sn-nav-prompt__head">
            <span className="sn-nav-prompt__title">
              {formatStr('rerouteOfferDelta', lang, { sign, mins })}
            </span>
            {prompt.fare_gate_change && <span className="sn-nav-prompt__badge">{t('navFareGateChange')}</span>}
          </div>
          <div className="sn-nav-prompt__actions">
            <Button size="sm" variant="primary" className="flex-1" onClick={acceptNavReroute}>
              {t('navAcceptReroute')}
            </Button>
            <Button size="sm" variant="soft" className="flex-1" onClick={declineNavReroute}>
              {t('navKeepRoute')}
            </Button>
          </div>
        </div>
      );
    }
    case 'wrong_floor':
      return (
        <div className="sn-nav-prompt" data-tone="attention" role="alert" data-sheet-ignore>
          <div className="sn-nav-prompt__title">
            {formatStr('wrongFloorHeadline', lang, {
              observed: prompt.observed.short_name,
              expected: prompt.expected.short_name,
            })}
          </div>
          <div className="sn-nav-prompt__actions">
            <Button
              size="sm"
              variant="primary"
              className="flex-1"
              onClick={() => confirmNavFloor(prompt.expected.level_id)}
            >
              {formatStr('switchToFloorLabel', lang, { floor: prompt.expected.short_name })}
            </Button>
            <Button
              size="sm"
              variant="soft"
              className="flex-1"
              onClick={() => confirmNavFloor(prompt.observed.level_id)}
            >
              {formatStr('rerouteFromFloorLabel', lang, { floor: prompt.observed.short_name })}
            </Button>
          </div>
        </div>
      );
    case 'elevator_wait_alternative':
      return (
        <div className="sn-nav-prompt" data-tone="route" role="status" data-sheet-ignore>
          <div className="sn-nav-prompt__title">
            {formatStr('elevatorWaitPrompt', lang, { seconds: prompt.waited_s })}
          </div>
          <div className="sn-nav-prompt__actions">
            <Button
              size="sm"
              variant="tinted"
              className="flex-1"
              onClick={() => setMidTripProfile('fastest')}
            >
              {t('navTakeStairsAlt')}
            </Button>
          </div>
        </div>
      );
    case 'step_free_blocked':
    case 'no_route':
      if (!blocked) {
        // A profile switch was refused: the route in force still stands.
        return (
          <div className="sn-nav-prompt" data-tone="danger" role="alert" data-sheet-ignore>
            <div className="sn-nav-prompt__title">{t(prompt.kind === 'step_free_blocked' ? 'navStepFreeBlocked' : 'noRouteGeneric')}</div>
          </div>
        );
      }
      // No route is left (a step-free trip is never moved onto steps): staff help, another try, or End.
      return (
        <div className="sn-nav-prompt" data-tone="danger" role="alert" data-sheet-ignore data-testid="nav-prompt-blocked">
          <div className="sn-nav-prompt__title">{t(prompt.kind === 'step_free_blocked' ? 'noRouteTitle' : 'navNoRouteTripTitle')}</div>
          {prompt.kind === 'step_free_blocked' && <p className="text-xs">{t('noRouteBody')}</p>}
          <p className="text-xs">{t('noRouteHelp')}</p>
          <Button size="sm" variant="ink" block onClick={() => toast(t('staffNotified'))}>
            <PhoneCall size={16} strokeWidth={2.3} aria-hidden />
            {t('askStaff')}
          </Button>
          <div className="sn-nav-prompt__actions">
            <Button size="sm" variant="primary" className="flex-1" data-testid="nav-prompt-retry" onClick={acceptNavReroute}>
              {t('navTryRouteAgain')}
            </Button>
            <Button size="sm" variant="soft" className="flex-1" onClick={endNav}>
              {t('end')}
            </Button>
          </div>
        </div>
      );
    case 'fix_position':
      return (
        <div className="sn-nav-prompt" data-tone="attention" role="status" data-sheet-ignore>
          <div className="sn-nav-prompt__actions">
            <Button size="sm" variant="tinted" className="flex-1" onClick={openFixModal}>
              {t('fixMyLocation')}
            </Button>
          </div>
        </div>
      );
    case 'confirm_arrival':
      return (
        <div className="sn-nav-prompt" data-tone="route" role="status" data-sheet-ignore>
          <div className="sn-nav-prompt__actions">
            <Button size="sm" variant="primary" className="flex-1" onClick={confirmNavArrival}>
              {t('navConfirmArrival')}
            </Button>
          </div>
        </div>
      );
  }
}

export function ArrivalCard({
  onDone,
  onViewDetails,
}: {
  onDone: () => void;
  onViewDetails?: () => void;
}) {
  const { t, lang } = useT();
  const station = useApp((s) => s.station);
  const routeTo = useApp((s) => s.routeTo);
  const toMapPin = useApp((s) => s.toMapPin);
  const storeProfiles = useApp((s) => s.storeProfiles);
  const savedSpots = useSavedSpots();
  const { toggleSavePoi, toggleSavePoint } = useApp.getState();
  const rustNav = useRustNav();

  const destPoi = useMemo(
    () => (routeTo && routeTo !== 'here' && routeTo !== 'map' ? station.pois.find((p) => p.id === routeTo) : undefined),
    [routeTo, station.pois],
  );
  const destPin = routeTo === 'map' ? toMapPin : null;
  const store = useMemo(() => (destPoi ? matchStoreProfile(destPoi, storeProfiles) : undefined), [destPoi, storeProfiles]);
  const heroSrc = useStoreHeroSrc(store);

  const savedSpot = useMemo(() => {
    if (destPoi) return savedSpots.find((r) => r.poi?.id === destPoi.id)?.spot;
    if (destPin) {
      return savedSpots.find(
        (r) =>
          (destPin.savedSpotId && r.spot.id === destPin.savedSpotId) ||
          (r.spot.poiId === null &&
            r.resolvedLevelId === destPin.levelId &&
            Math.hypot(r.eastM - destPin.x, r.northM - destPin.y) < 0.5),
      )?.spot;
    }
    return undefined;
  }, [destPoi, destPin, savedSpots]);
  const isSaved = Boolean(savedSpot);

  const title = savedSpot?.name
    ?? (destPoi
      ? pickL10n(destPoi.name, lang)
      : destPin
        ? pickL10n(mapPinName(station, destPin.levelId, destPin.name), lang)
        : t('arrivedShort'));
  const signage = destPoi ? secondaryJa(destPoi.name, lang) : undefined;
  const signageJa = signage && signage !== title ? signage : undefined;

  const floorLabel =
    rustNav?.arrival?.level.short_name ||
    (destPoi ? floorShort(station, destPoi.levelId) : destPin ? floorShort(station, destPin.levelId) : '');

  const sections = store ? storeSections(store) : null;
  const showHero = Boolean(store && sections?.hero && heroSrc);
  const showHours = Boolean(store && sections?.hours && store.hours);
  const topBadges = store && sections?.badges ? (store.badges ?? []).slice(0, 3) : [];
  const showSidecarMeta = showHours || topBadges.length > 0;

  const canSave = Boolean(destPoi || destPin);
  const onToggleSave = () => {
    if (destPoi) {
      const res = toggleSavePoi(destPoi.id);
      if (res.status === 'limit_reached') {
        toast(pickL10n(MY_SPOTS_LIMIT_MESSAGE, lang));
        return;
      }
      toast(res.status === 'removed' ? t('removedToast') : t('savedToast'));
    } else if (destPin) {
      const res = toggleSavePoint({ ...destPin, name: title });
      if (res.status === 'limit_reached') {
        toast(pickL10n(MY_SPOTS_LIMIT_MESSAGE, lang));
        return;
      }
      toast(res.status === 'removed' ? t('removedToast') : t('savedToast'));
    }
  };

  return (
    <div className="px-4 pb-3 grid gap-2.5" data-testid="nav-arrival-card" data-sheet-ignore>
      <div className="flex items-center gap-2 flex-wrap">
        <span
          className="inline-flex items-center gap-1.5 rounded-full px-2.5 py-1 text-xs font-bold"
          style={{
            background: 'color-mix(in srgb, var(--sn-color-ok) 14%, transparent)',
            color: 'var(--sn-color-ok)',
          }}
          data-testid="nav-arrival-badge"
        >
          <Check size={14} strokeWidth={2.8} aria-hidden />
          {t('arrived')}
        </span>
        {floorLabel && <FloorTag>{floorLabel}</FloorTag>}
      </div>

      <div className="flex items-center gap-3">
        {showHero && heroSrc && (
          <img
            src={heroSrc}
            alt={title}
            className="w-14 h-14 rounded-lg object-cover shrink-0"
            data-testid="nav-arrival-hero"
          />
        )}
        <div className="min-w-0 flex-1">
          <div className="sn-h2 sn-clamp-2" data-testid="nav-arrival-title">
            {title}
          </div>
          {signageJa && (
            <p lang="ja" className="sn-signage-ja m-0 mt-0.5" data-testid="nav-arrival-secondary-ja">
              {signageJa}
            </p>
          )}
        </div>
        {canSave && (
          <button
            type="button"
            className="inline-flex items-center gap-1.5 rounded-full px-3 py-1.5 text-xs font-semibold shrink-0 cursor-pointer border-0"
            style={{
              background: isSaved
                ? 'color-mix(in srgb, var(--sn-color-star) 18%, transparent)'
                : 'var(--sn-color-fill)',
              color: isSaved ? 'var(--sn-color-warn)' : 'var(--sn-color-ink)',
            }}
            aria-pressed={isSaved}
            data-testid="nav-arrival-save"
            onClick={onToggleSave}
          >
            <Star
              size={14}
              strokeWidth={2.2}
              fill={isSaved ? 'var(--sn-color-star)' : 'none'}
              color={isSaved ? 'var(--sn-color-star)' : 'currentColor'}
              aria-hidden
            />
            <span>{isSaved ? t('saved') : t('save')}</span>
          </button>
        )}
      </div>

      {showSidecarMeta && (
        <div className="grid gap-1.5" data-testid="nav-arrival-sidecar">
          {showHours && store?.hours && (
            <div className="flex items-center gap-1.5 text-xs sn-sub sn-sign" data-testid="nav-arrival-hours">
              <Clock size={12} strokeWidth={2.3} aria-hidden />
              <span>{store.hours}</span>
            </div>
          )}
          {topBadges.length > 0 && (
            <div className="flex items-center gap-1.5 flex-wrap" data-testid="nav-arrival-badges">
              {topBadges.map((b) => (
                <Pill key={b} tone="route">
                  {BADGE_LABEL[b][lang]}
                </Pill>
              ))}
            </div>
          )}
        </div>
      )}

      <div className="flex items-center gap-2 pt-0.5">
        {destPoi && onViewDetails && (
          <Button
            size="sm"
            variant="soft"
            className="flex-1"
            data-testid="nav-arrival-details"
            onClick={onViewDetails}
          >
            {t('viewDetails')}
          </Button>
        )}
        <Button
          size="sm"
          variant="primary"
          className="flex-1"
          data-testid="nav-arrival-done"
          onClick={onDone}
        >
          {t('done')}
        </Button>
      </div>
    </div>
  );
}

/**
 * Compact 132 pt collapsed active nav HUD driven by Rust `NavState.hud`:
 * Row 1: Remaining time + distance + arrival clock
 * Row 2: Floor-leg trip strip (`hud.strip` / `hud.strip_at`)
 * Row 3: 3 compact controls (`Overview`, `Options`, `End`) so 360 px phones never wrap.
 */
export function NavHeader() {
  const { t, lang } = useT();
  const active = useActiveRoute();
  const station = useApp((s) => s.station);
  const follow = useApp((s) => s.follow);
  const headingUp = useApp((s) => s.headingUp);
  const navOverview = useApp((s) => s.navOverview);
  const navOptionsOpen = useApp((s) => s.navOptionsOpen);
  const playing = useApp((s) => s.playing);
  const showDemoControls = shouldShowDemoControls(useApp((s) => s.showDemoControls));
  const profile = useApp((s) => s.profile);
  const voicePref = useApp((s) => s.voicePref);
  const suggestedLevelId = useApp((s) => s.suggestedLevelId);
  const zoneAmbiguous = useApp((s) => s.zoneAmbiguous);
  const positionAvailable = useApp((s) => s.positionAvailable);
  const positionAccuracyM = useApp((s) => s.positionAccuracyM);
  const floorLocked = useApp((s) => s.floorLocked);
  const floorConfidence = useApp((s) => s.floorConfidence);
  const {
    setNavOverview,
    setNavOptionsOpen,
    peekFloor,
    setPlaying,
    setVoicePref,
    stepNav,
    setMidTripProfile,
    confirmNavFloor,
    openFixModal,
    openZoneDialog,
    endNav,
    finishArrivalNav,
  } = useApp.getState();
  const positionStatus = derivePositionStatus(positionAvailable, {
    zoneAmbiguous,
    accuracyM: positionAccuracyM,
    floorLocked,
    floorConfidence,
  });
  const rustNav = useRustNav();
  const liveProgress = useLiveNavProgress();

  if (!active) {
    // Blocked (ADR-05): the withdrawn route leaves no time, strip or steps; only what to do now.
    if (rustNav?.phase.kind !== 'blocked' || !rustNav.prompt) return null;
    return (
      <div className="px-4 pb-2.5">
        <NavPromptCard prompt={rustNav.prompt} blocked />
      </div>
    );
  }

  const arrived = rustNav ? rustNav.phase.kind === 'arrived' : false;
  const totalM = Math.max(0.1, active.route.cumulative[active.route.cumulative.length - 1] ?? 1);
  const progressM = Math.min(totalM, Math.max(0, rustNav?.progress_m ?? liveProgress));
  const remainingM = rustNav ? rustNav.hud.remaining_m : active.route.path.lengthM;
  const remainingS = rustNav ? rustNav.hud.remaining_s : active.route.path.seconds;
  const strip = rustNav?.hud.strip ?? [];
  const stripAt = arrived ? 1 : (rustNav?.hud.strip_at ?? rustNav?.hud.progress ?? 0);
  const scrubPct = Math.min(100, Math.max(0, (progressM / totalM) * 100));

  const onDemoScrub = (metres: number) => {
    cancelPendingOffRoute();
    const d = Math.min(totalM, Math.max(0, metres));
    navState.easeTarget = null;
    navState.progress = d;
    pointAt(active.route, d, navState);
    navState.placed = true;
    const scrubbed = knzRuntime.scrubPosition({ progress_m: d });
    if (scrubbed?.nav) setRustNavState(scrubbed.nav);
    const s = useApp.getState();
    const zOf = (id: string) => station.floors.find((f) => f.levelId === id)?.zM ?? 0;
    const nextStep = scrubbed?.nav?.step_index ?? stepIndexAtProgress(active.route, d);
    const estLevel = scrubbed?.estimate?.level_id;
    const nextLevel =
      (estLevel ? station.levelAlias[estLevel] ?? estLevel : null) ??
      levelAtProgress(active.route, d, s.viewMode, zOf);
    const doneAtEnd = scrubbed?.nav?.phase.kind === 'arrived' || d >= totalM - 0.05;
    useApp.setState({
      stepIndex: nextStep,
      ...(s.navOverview ? {} : { activeLevel: nextLevel || s.activeLevel }),
      playing: doneAtEnd ? false : s.playing,
    });
    emitNavProgress();
  };

  const minutes = remainingS < 60 ? 0 : Math.max(1, Math.round(remainingS / 60));
  const eta = new Date(clock.now() + remainingS * 1000);
  const etaText = `${eta.getHours()}:${String(eta.getMinutes()).padStart(2, '0')}`;

  const remainingLabel = arrived
    ? t('arrivedShort')
    : minutes === 0
      ? t('lessThanMin')
      : formatStr('formatRemaining', lang, { time: formatStr('formatMinutes', lang, { m: minutes }) });

  const followingHeadingUp = follow && headingUp && !navOverview;
  const toneCss = arrived ? 'var(--sn-color-ok)' : ROUTE_COLOR[active.tone].css;

  const floorShortOf = (levelId: string): string => floorShort(station, levelId) || levelId;

  const arrivedFloorTarget = (() => {
    if (arrived) return null;
    if (suggestedLevelId) {
      return { levelId: suggestedLevelId, shortName: floorShortOf(suggestedLevelId) };
    }
    if (rustNav?.transition?.to.level_id) {
      const to = rustNav.transition.to;
      return { levelId: to.level_id, shortName: to.short_name || floorShortOf(to.level_id) };
    }
    return null;
  })();

  const onPeekFloor = (idx: number, levelId: string) => {
    peekFloor(levelId);
    knzRuntime.showRouteFloor(idx);
  };

  const onSelectProfile = (p: RouteProfile) => {
    const out = setMidTripProfile(p);
    if (out === 'step_free_blocked_by_outage') {
      toast(t('navStepFreeBlocked'));
    } else if (out === 'no_route') {
      toast(t(p === 'stepfree' ? 'noRouteTitle' : 'noRouteGeneric'));
    }
  };

  if (arrived) {
    return (
      <ArrivalCard
        onDone={() => finishArrivalNav()}
        onViewDetails={() => finishArrivalNav({ openDetails: true })}
      />
    );
  }

  return (
    <div className="px-4 pb-2.5">
      <div className="flex items-baseline gap-2.5 flex-wrap">
        <span className="sn-bigtime sn-sign">{remainingLabel}</span>
        <span className="sn-sub sn-sign">
          {formatMetres(remainingM)} · {formatStr('formatArrival', lang, { hhmm: etaText })}
        </span>
        {positionStatus === 'ambiguous' && (
          <Pill tone="warn" data-testid="nav-position-ambiguous">
            {zoneAmbiguous ? t('positionAmbiguous') : t('positionApproximate')}
          </Pill>
        )}
      </div>

      <TripStrip segments={strip} stripAt={stripAt} toneCss={toneCss} showProgress={showDemoControls} onPeekFloor={onPeekFloor} />

      {showDemoControls && (
        <div className="sn-nav-demo-bar mt-2" data-testid="nav-demo-controls" data-sheet-ignore>
          <div
            className="sn-scrubber"
            style={
              {
                '--sn-scrub-pct': `${scrubPct.toFixed(2)}%`,
                '--sn-scrub-color': toneCss,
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
              max={totalM}
              step={0.1}
              value={progressM}
              aria-label={t('routeProgress')}
              aria-valuetext={`${Math.round(progressM)}m / ${Math.round(totalM)}m`}
              data-testid="nav-demo-scrubber"
              onChange={(e) => onDemoScrub(Number(e.target.value))}
            />
          </div>
          <div className="sn-nav-options__step">
            <Button size="sm" variant="soft" onClick={() => stepNav(-1)} aria-label={t('prev')}>
              <ChevronLeft size={15} strokeWidth={2.4} aria-hidden />
              {t('prev')}
            </Button>
            <Button size="sm" variant={playing ? 'tinted' : 'soft'} className="flex-1" onClick={() => setPlaying(!playing)}>
              {playing ? <Pause size={14} strokeWidth={2.4} aria-hidden /> : <Play size={14} strokeWidth={2.4} aria-hidden />}
              {playing ? t('pause') : t('resume')}
            </Button>
            <Button size="sm" variant="soft" onClick={() => stepNav(1)} aria-label={t('next')}>
              {t('next')}
              <ChevronRight size={15} strokeWidth={2.4} aria-hidden />
            </Button>
          </div>
        </div>
      )}

      {zoneAmbiguous && (
        <div className="mt-2" data-sheet-ignore>
          <Button size="sm" variant="tinted" block data-testid="nav-zone-ambiguous-chip" onClick={openZoneDialog}>
            {t('zoneAmbiguousPrompt')}
          </Button>
        </div>
      )}

      {arrivedFloorTarget && (
        <div className="mt-2" data-sheet-ignore>
          <Button
            size="sm"
            variant="tinted"
            block
            onClick={() => confirmNavFloor(arrivedFloorTarget.levelId)}
          >
            {formatStr('arrivedOnFloor', lang, { floor: arrivedFloorTarget.shortName })}
          </Button>
        </div>
      )}

      {rustNav?.prompt && <NavPromptCard prompt={rustNav.prompt} />}

      {navOptionsOpen && (
        <div className="sn-nav-options mt-2" data-sheet-ignore>
          <div className="sn-nav-options__profiles">
            {(['fastest', 'stepfree', 'indoor'] as const).map((p) => (
              <Button
                key={p}
                size="sm"
                variant={profile === p ? 'primary' : 'soft'}
                className="flex-1"
                onClick={() => onSelectProfile(p)}
              >
                {t(PROFILE_SHORT[p])}
              </Button>
            ))}
          </div>
          <div className="sn-nav-options__voice">
            <span className="sn-sub sn-sign text-xs">{t('voiceGuidance')}</span>
            <div className="flex gap-1.5">
              {(['off', 'alerts', 'full'] as const).map((v) => (
                <Button
                  key={v}
                  size="sm"
                  variant={voicePref === v ? 'primary' : 'soft'}
                  className="flex-1"
                  onClick={() => setVoicePref(v)}
                >
                  {t(v === 'off' ? 'voiceOff' : v === 'alerts' ? 'voiceAlerts' : 'voiceFull')}
                </Button>
              ))}
            </div>
          </div>
          {showDemoControls && (
            <div className="sn-nav-options__step">
              <Button size="sm" variant="soft" onClick={() => stepNav(-1)} aria-label={t('prev')}>
                <ChevronLeft size={15} strokeWidth={2.4} aria-hidden />
                {t('prev')}
              </Button>
              <Button size="sm" variant={playing ? 'tinted' : 'soft'} className="flex-1" onClick={() => setPlaying(!playing)}>
                {playing ? <Pause size={14} strokeWidth={2.4} aria-hidden /> : <Play size={14} strokeWidth={2.4} aria-hidden />}
                {playing ? t('pause') : t('resume')}
              </Button>
              <Button size="sm" variant="soft" onClick={() => stepNav(1)} aria-label={t('next')}>
                {t('next')}
                <ChevronRight size={15} strokeWidth={2.4} aria-hidden />
              </Button>
            </div>
          )}
          <Button size="sm" variant="soft" block onClick={openFixModal}>
            <Crosshair size={14} strokeWidth={2.2} aria-hidden />
            {t('fixMyLocation')}
          </Button>
        </div>
      )}

      <div className="sn-nav-controls-3 mt-2.5" data-sheet-ignore>
        <Button
          size="sm"
          variant={followingHeadingUp ? 'soft' : 'tinted'}
          className="flex-1 whitespace-nowrap"
          onClick={() => setNavOverview(followingHeadingUp)}
        >
          {followingHeadingUp ? (
            <>
              <MapIcon size={15} strokeWidth={2.2} aria-hidden />
              <span>{t('overview')}</span>
            </>
          ) : (
            <>
              <Navigation size={15} strokeWidth={2.2} aria-hidden />
              <span>{t('headingUp')}</span>
            </>
          )}
        </Button>
        <Button
          size="sm"
          variant={navOptionsOpen ? 'tinted' : 'soft'}
          className="flex-1 whitespace-nowrap"
          aria-expanded={navOptionsOpen}
          onClick={() => setNavOptionsOpen(!navOptionsOpen)}
        >
          <SlidersHorizontal size={15} strokeWidth={2.2} aria-hidden />
          <span>{t('navOptions')}</span>
        </Button>
        <span className="sn-nav-controls-3__sep" aria-hidden="true" />
        <Button size="sm" variant="danger" className="min-w-[74px] whitespace-nowrap" onClick={endNav}>
          <span>{t('end')}</span>
        </Button>
      </div>
    </div>
  );
}

export function NavBody() {
  const { t, lang } = useT();
  const active = useActiveRoute();
  const stepIndex = useApp((s) => s.stepIndex);
  const showDemoControls = shouldShowDemoControls(useApp((s) => s.showDemoControls));
  const { rerouteAround, setAllowStairsPreview } = useApp.getState();

  if (!active) return null;

  const reroute = (step: RouteStep) => {
    const prevElevators = active.route.summary.connectors
      .filter((c) => c.kind === 'elevator' && c.connectorId)
      .map((c) => c.connectorId!);
    rerouteAround(step.connectorId!, prevElevators);
    toast(formatStr('reroutingAroundToast', lang, { id: step.connectorId! }));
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

      {showDemoControls && (
        <div className="px-4 pt-1 pb-2">
          <Button variant="soft" size="sm" block onClick={() => useApp.getState().setMenuOpen(true)}>
            <SlidersHorizontal size={15} strokeWidth={2.2} aria-hidden />
            {t('demoControls')}
          </Button>
        </div>
      )}
    </div>
  );
}
