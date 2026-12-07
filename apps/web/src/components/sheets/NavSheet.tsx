import {
  ChevronLeft,
  ChevronRight,
  Crosshair,
  Flag,
  Map as MapIcon,
  Navigation,
  Pause,
  Play,
  SlidersHorizontal,
  TriangleAlert,
  X,
} from 'lucide-react';
import { useSyncExternalStore } from 'react';
import { toast } from 'sonner';
import { formatMetres } from '../../domain/format.ts';
import type { GuidedRoute, RouteStep } from '../../domain/guidance.ts';
import type { RouteProfile } from '../../domain/types.ts';
import { formatStr, useT } from '../../i18n/index.ts';
import { PROFILE_SHORT } from '../../i18n/strings.ts';
import { ROUTE_COLOR, useActiveRoute } from '../../state/derived.ts';
import {
  cancelPendingOffRoute,
  emitNavProgress,
  getRustNavState,
  navState,
  subscribeRustNavState,
} from '../../state/nav.ts';
import { useApp } from '../../state/store.ts';
import { knzRuntime } from '../../wasm/runtime.ts';
import type { QuickPickItem, RustConnectorKind, RustNavPrompt, RustStripSegment } from '../../wasm/types.ts';
import { Button } from '../ui/Button.tsx';
import { RerouteNotice } from './RerouteNotice.tsx';
import { StepList } from './StepList.tsx';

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

function TripStrip({
  segments,
  stripAt,
  toneCss,
  onPeekFloor,
}: {
  segments: RustStripSegment[];
  stripAt: number;
  toneCss: string;
  onPeekFloor: (index: number, levelId: string) => void;
}) {
  const { t } = useT();
  const pct = Math.min(100, Math.max(0, stripAt * 100));
  if (segments.length === 0) {
    return (
      <div
        className="sn-nav-progress mt-2"
        role="progressbar"
        aria-label={t('routeProgress')}
        aria-valuemin={0}
        aria-valuemax={100}
        aria-valuenow={Math.round(pct)}
      >
        <div className="sn-nav-progress__fill" style={{ width: `${pct.toFixed(1)}%`, background: toneCss }} />
      </div>
    );
  }
  return (
    <div
      className="sn-strip mt-2"
      role="group"
      aria-label={t('routeProgress')}
      data-sheet-ignore
    >
      <div className="sn-strip__track">
        <div className="sn-strip__fill" style={{ width: `${pct.toFixed(1)}%`, background: toneCss }} />
        <span className="sn-strip__dot" style={{ left: `${pct.toFixed(1)}%`, background: toneCss }} aria-hidden="true" />
      </div>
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

function NavPromptCard({ prompt }: { prompt: RustNavPrompt }) {
  const { t, lang } = useT();
  const {
    acceptNavReroute,
    declineNavReroute,
    confirmNavFloor,
    confirmNavArrival,
    setMidTripProfile,
    openFixModal,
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
      return (
        <div className="sn-nav-prompt" data-tone="danger" role="alert" data-sheet-ignore>
          <div className="sn-nav-prompt__title">{t('navStepFreeBlocked')}</div>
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
  const profile = useApp((s) => s.profile);
  const voicePref = useApp((s) => s.voicePref);
  const fixModalOpen = useApp((s) => s.fixModalOpen);
  const quickPicks = useApp((s) => s.quickPicks);
  const suggestedLevelId = useApp((s) => s.suggestedLevelId);
  const zoneAmbiguous = useApp((s) => s.zoneAmbiguous);
  const {
    setNavOverview,
    setNavOptionsOpen,
    setActiveLevel,
    setFollow,
    setPlaying,
    setVoicePref,
    stepNav,
    setMidTripProfile,
    confirmNavFloor,
    openFixModal,
    closeFixModal,
    applyFixQuickPick,
    confirmFixZone,
    startMapPick,
    endNav,
    clearRoute,
  } = useApp.getState();
  const rustNav = useRustNav();

  if (!active) return null;

  const arrived = rustNav ? rustNav.phase.kind === 'arrived' : false;
  const remainingM = rustNav ? rustNav.hud.remaining_m : active.route.path.lengthM;
  const remainingS = rustNav ? rustNav.hud.remaining_s : active.route.path.seconds;
  const strip = rustNav?.hud.strip ?? [];
  const stripAt = arrived ? 1 : (rustNav?.hud.strip_at ?? rustNav?.hud.progress ?? 0);

  const minutes = remainingS < 60 ? 0 : Math.max(1, Math.round(remainingS / 60));
  const eta = new Date(Date.now() + remainingS * 1000);
  const etaText = `${eta.getHours()}:${String(eta.getMinutes()).padStart(2, '0')}`;

  const remainingLabel = arrived
    ? t('arrivedShort')
    : minutes === 0
      ? t('lessThanMin')
      : formatStr('formatRemaining', lang, { time: formatStr('formatMinutes', lang, { m: minutes }) });

  const followingHeadingUp = follow && headingUp && !navOverview;
  const toneCss = arrived ? 'var(--sn-color-ok)' : ROUTE_COLOR[active.tone].css;

  const floorShortOf = (levelId: string): string => {
    const canon = station.levelAlias[levelId] ?? levelId;
    return station.floors.find((f) => f.levelId === canon || f.levelId === levelId)?.shortName ?? levelId;
  };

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

  const quickPickLabel = (item: QuickPickItem): string => {
    if (lang === 'ja') return item.label_ja || item.name?.ja || item.label_en || item.name?.en || item.kind;
    return item.label_en || item.name?.en || item.label_ja || item.name?.ja || item.kind;
  };

  const onPeekFloor = (idx: number, levelId: string) => {
    setFollow(false);
    const canon = station.levelAlias[levelId] ?? levelId;
    setActiveLevel(canon);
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

  return (
    <div className="px-4 pb-2.5">
      <div className="flex items-baseline gap-2.5">
        <span className="sn-bigtime sn-sign" style={{ color: arrived ? 'var(--sn-color-ok)' : undefined }}>
          {remainingLabel}
        </span>
        {!arrived && (
          <span className="sn-sub sn-sign">
            {formatMetres(remainingM)} · {formatStr('formatArrival', lang, { hhmm: etaText })}
          </span>
        )}
      </div>

      <TripStrip segments={strip} stripAt={stripAt} toneCss={toneCss} onPeekFloor={onPeekFloor} />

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

      {fixModalOpen && (
        <div className="sn-nav-prompt mt-2" data-tone="route" role="dialog" aria-label={t('fixSheetTitle')} data-sheet-ignore>
          <div className="sn-nav-prompt__head">
            <span className="sn-nav-prompt__title">{t('fixSheetTitle')}</span>
            <button type="button" className="sn-link text-xs" onClick={closeFixModal} aria-label={t('close')}>
              <X size={15} strokeWidth={2.4} aria-hidden />
            </button>
          </div>
          <p className="sn-sub text-xs mb-2">{t('fixSheetHint')}</p>
          {(station.hasZones || zoneAmbiguous) && (
            <div className="flex gap-1.5 mb-2">
              <Button
                size="sm"
                variant={zoneAmbiguous ? 'primary' : 'soft'}
                className="flex-1"
                onClick={() => confirmFixZone(true)}
              >
                {t('paidZone')}
              </Button>
              <Button
                size="sm"
                variant={zoneAmbiguous ? 'tinted' : 'soft'}
                className="flex-1"
                onClick={() => confirmFixZone(false)}
              >
                {t('freeZone')}
              </Button>
            </div>
          )}
          {quickPicks.length > 0 && (
            <div className="grid gap-1 mb-2 max-h-44 overflow-y-auto">
              {quickPicks.map((item) => (
                <button
                  key={item.poi_id ?? `node-${item.node_id}`}
                  type="button"
                  className="flex items-center justify-between gap-2 px-2.5 py-1.5 rounded-lg bg-[var(--sn-color-surface)] text-left text-xs hover:opacity-90"
                  onClick={() => {
                    applyFixQuickPick(item);
                    toast(t('teleportedToast'));
                  }}
                >
                  <span className="truncate font-medium">{quickPickLabel(item)}</span>
                  <span className="sn-sign text-[11px] opacity-75 shrink-0">{floorShortOf(item.level_id)}</span>
                </button>
              ))}
            </div>
          )}
          <Button
            size="sm"
            variant="tinted"
            block
            onClick={() => {
              closeFixModal();
              startMapPick('teleport');
            }}
          >
            <Crosshair size={14} strokeWidth={2.2} aria-hidden />
            {t('pickOnMap')}
          </Button>
        </div>
      )}

      {navOptionsOpen && !arrived && (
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
          <Button size="sm" variant="soft" block onClick={openFixModal}>
            <Crosshair size={14} strokeWidth={2.2} aria-hidden />
            {t('fixMyLocation')}
          </Button>
        </div>
      )}

      <div className="sn-nav-controls-3 mt-2.5" data-sheet-ignore>
        {arrived ? (
          <Button variant="primary" className="flex-1" onClick={clearRoute}>
            {t('done')}
          </Button>
        ) : (
          <>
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
            <Button size="sm" variant="danger" className="min-w-[74px] whitespace-nowrap" onClick={endNav}>
              <span>{t('end')}</span>
            </Button>
          </>
        )}
      </div>
    </div>
  );
}

export function NavBody() {
  const { t, lang } = useT();
  const active = useActiveRoute();
  const stepIndex = useApp((s) => s.stepIndex);
  const { rerouteAround, setAllowStairsPreview } = useApp.getState();

  if (!active) return null;

  const reroute = (step: RouteStep) => {
    const prevElevators = active.route.summary.connectors
      .filter((c) => c.kind === 'elevator' && c.connectorId)
      .map((c) => c.connectorId!);
    rerouteAround(step.connectorId!, step.fromNodeId, prevElevators);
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

      <div className="px-4 pt-1 pb-2">
        <Button variant="soft" size="sm" block onClick={() => useApp.getState().setMenuOpen(true)}>
          <SlidersHorizontal size={15} strokeWidth={2.2} aria-hidden />
          {t('demoControls')}
        </Button>
      </div>
    </div>
  );
}
