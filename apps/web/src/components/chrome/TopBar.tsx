import {
  ArrowDown,
  ArrowRight,
  ArrowUp,
  ArrowUpDown,
  ArrowUpLeft,
  ArrowUpRight,
  ChevronDown,
  ChevronLeft,
  CornerUpLeft,
  CornerUpRight,
  DoorOpen,
  Flag,
  MapPin,
  Menu,
  MoveRight,
  TriangleAlert,
  Undo2,
  X,
} from 'lucide-react';
import { useEffect, useRef, useSyncExternalStore } from 'react';
import { storeSections } from '../../data/placeContent.ts';
import { matchStoreProfile } from '../../data/storePages.ts';
import { formatMetres } from '../../domain/format.ts';
import { markerLabel } from '../../domain/labels.ts';
import { StepIcon } from '../../icons/index.tsx';
import { formatStr, pickL10n, useT } from '../../i18n/index.ts';
import { HERE_NAME, mapPinName, useActiveRoute, useHasPosition } from '../../state/derived.ts';
import { DEV_TOOLS } from '../../state/devTools.ts';
import { getCueAnnouncement, getRustNavState, subscribeCueAnnouncement, subscribeRustNavState } from '../../state/nav.ts';
import { useApp, type MapPin as MapPinData, type RouteEndpoint } from '../../state/store.ts';
import type { RustNavGlyph, RustTransitionState } from '../../wasm/types.ts';
import { useStoreHeroSrc } from '../sheets/useStoreHero.ts';
import { IconButton } from '../ui/IconButton.tsx';
import { Pill } from '../ui/Pill.tsx';
import { DemoWalkPanel } from './DemoWalkPanel.tsx';
import { OpsPanel, StationSwitcher, useElevatorStatus } from './OpsPanel.tsx';

export function useStationLabel() {
  const { locale, lang } = useT();
  const station = useApp((s) => s.station);
  const name = pickL10n(station.meta.name, lang);
  return locale === 'ja' && station.meta.source === 'synthetic' && !name.endsWith('駅') ? `${name}駅` : name;
}

/** "EV 運転中" / "EV休止 1" — the one line of live status worth a permanent place. */
export function EvStatus({ down }: { down: number }) {
  const { t } = useT();
  return (
    <span className="sn-evstatus" data-tone={down ? 'danger' : 'ok'}>
      <i aria-hidden="true" />
      {down ? (
        <>
          {t('evStatusOut')} <span className="sn-sign">{down}</span>
        </>
      ) : (
        t('evStatusOk')
      )}
    </span>
  );
}

/**
 * Mobile corner chrome: the whole top edge of the map stays open.
 * Left: station name + live elevator status (opens the ops panel). Right: language, menu.
 */
function CornerChrome() {
  const { t, locale } = useT();
  const opsOpen = useApp((s) => s.opsOpen);
  const demoBundles = useApp((s) => s.demoBundles);
  const { setLocale, setMenuOpen, setOpsOpen } = useApp.getState();
  const popoverRef = useRef<HTMLDivElement>(null);
  const { elevators, down } = useElevatorStatus();
  const stationLabel = useStationLabel();
  const hasStations = demoBundles.length > 0;
  // Without dev tools the popover holds only the station switcher.
  const canOpenOps = hasStations || DEV_TOOLS;
  const stationAriaParts = [stationLabel];
  if (elevators.length > 0) {
    stationAriaParts.push(down.length ? `${t('evStatusOut')} ${down.length}` : t('evStatusOk'));
  }
  if (hasStations) {
    stationAriaParts.push(t('switchStation'));
  }
  const stationAriaLabel = stationAriaParts.join(' · ');

  useEffect(() => {
    if (!opsOpen) return;
    const onDown = (e: PointerEvent) => {
      if (popoverRef.current && !popoverRef.current.contains(e.target as Node)) setOpsOpen(false);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') setOpsOpen(false);
    };
    window.addEventListener('pointerdown', onDown);
    window.addEventListener('keydown', onKey);
    return () => {
      window.removeEventListener('pointerdown', onDown);
      window.removeEventListener('keydown', onKey);
    };
  }, [opsOpen, setOpsOpen]);

  return (
    <div className="sn-corners">
      <div className="sn-corners__side" ref={popoverRef} data-sn-obstacle>
        <button
          type="button"
          className="sn-station-pill sn-material sn-hit"
          aria-expanded={canOpenOps ? opsOpen : undefined}
          aria-haspopup={canOpenOps ? 'dialog' : undefined}
          aria-label={stationAriaLabel}
          onClick={() => canOpenOps && setOpsOpen(!opsOpen)}
        >
          <span className="sn-brandmark" aria-hidden="true" />
          <span className="sn-station-pill__name sn-clamp-1">{stationLabel}</span>
          {elevators.length > 0 && (
            <>
              <span className="sn-station-pill__sep" aria-hidden="true" />
              <EvStatus down={down.length} />
            </>
          )}
          {canOpenOps && (
            <ChevronDown size={13} strokeWidth={2.5} className="sn-chev" data-open={opsOpen} aria-hidden />
          )}
        </button>

        {opsOpen && canOpenOps && (
          <div className="sn-ops-popover sn-swap sn-swap--down" role="dialog" aria-label={hasStations ? t('switchStation') : t('opsDemo')}>
            <div className="flex items-center justify-between gap-2 pb-1.5">
              <div className="sn-row__title">{hasStations ? t('switchStation') : t('opsDemo')}</div>
              <IconButton label={t('close')} variant="soft" className="sn-icon-btn--sm" onClick={() => setOpsOpen(false)}>
                <X size={16} strokeWidth={2.4} aria-hidden />
              </IconButton>
            </div>
            {hasStations && (
              <>
                <StationSwitcher onSelect={() => setOpsOpen(false)} />
                {DEV_TOOLS && (
                  <>
                    <div className="sn-popover-sep" aria-hidden="true" />
                    <div className="sn-sec__title mb-1">{t('opsDemo')}</div>
                  </>
                )}
              </>
            )}
            {DEV_TOOLS && (
              <>
                <OpsPanel />
                <div className="sn-popover-sep" aria-hidden="true" />
                <div className="sn-sec__title mb-1">{t('demoWalkSimulator')}</div>
                <DemoWalkPanel onAction={() => setOpsOpen(false)} />
              </>
            )}
          </div>
        )}
      </div>

      <div className="sn-corners__side sn-material sn-corners__tools" data-sn-obstacle>
        {/* the label is written in the language it switches to, so it is announced in that language */}
        <button type="button" className="sn-lang sn-hit" lang={locale === 'ja' ? 'en' : 'ja'} aria-label={t('switchLang')} onClick={() => setLocale(locale === 'ja' ? 'en' : 'ja')}>
          {locale === 'ja' ? 'EN' : '日本語'}
        </button>
        <IconButton label={t('menu')} className="sn-icon-btn--sm" onClick={() => setMenuOpen(true)}>
          <Menu size={20} strokeWidth={2.3} aria-hidden />
        </IconButton>
      </div>
    </div>
  );
}

export function MapPickBanner() {
  const { t } = useT();
  const mapPick = useApp((s) => s.mapPick);
  const cancelMapPick = useApp((s) => s.cancelMapPick);
  if (!mapPick) return null;
  return (
    <div className="sn-pick-banner sn-swap sn-swap--down" role="status" aria-live="polite">
      <MapPin size={19} strokeWidth={2.4} aria-hidden className="flex-none" />
      <span className="flex-1 min-w-0 sn-clamp-2">
        {mapPick === 'teleport' ? t('pickTeleportPrompt') : mapPick === 'from' ? t('pickOriginPrompt') : t('pickDestPrompt')}
      </span>
      <button type="button" className="sn-pick-banner__cancel sn-hit" onClick={cancelMapPick}>
        {t('cancel')}
      </button>
    </div>
  );
}

/** Both ends of the journey, by name; `short` gives the signage-length form for the summary line. */
function useEndpointNames() {
  const { lang } = useT();
  const station = useApp((s) => s.station);
  const routeFrom = useApp((s) => s.routeFrom);
  const routeTo = useApp((s) => s.routeTo);
  const fromMapPin = useApp((s) => s.fromMapPin);
  const toMapPin = useApp((s) => s.toMapPin);
  const hasPosition = useHasPosition();
  const resolve = (ep: RouteEndpoint | null, pin: MapPinData | null): { full: string; short: string } | null => {
    if (!ep) return null;
    if (ep === 'here') {
      const label = pickL10n(HERE_NAME, lang);
      return hasPosition ? { full: label, short: label } : null;
    }
    if (ep === 'map') {
      const name = pin ? pickL10n(mapPinName(station, pin.levelId, pin.name), lang) : null;
      return name ? { full: name, short: name } : null;
    }
    const poi = station.pois.find((p) => p.id === ep);
    return poi ? { full: pickL10n(poi.name, lang), short: markerLabel(poi, lang) } : null;
  };
  return { from: resolve(routeFrom, fromMapPin), to: resolve(routeTo, toMapPin), routeTo };
}

/**
 * Route endpoints. On a phone, once a route exists, the card folds down to one summary
 * line ("現在地 → 12番線") so the map keeps its height; tapping the line opens the editor again.
 */
export function Endpoints({ foldable = false }: { foldable?: boolean }) {
  const { t } = useT();
  const { from, to, routeTo } = useEndpointNames();
  const hasRoute = useActiveRoute() != null;
  const open = useApp((s) => s.endpointsOpen);
  const { back, openSearch, startMapPick, swapEndpoints, setEndpointsOpen } = useApp.getState();
  const folded = foldable && hasRoute && !open && !!from && !!to;

  if (folded)
    return (
      <div className="sn-endsum sn-material sn-swap sn-swap--down">
        <IconButton label={t('back')} onClick={back}>
          <ChevronLeft size={24} strokeWidth={2.4} aria-hidden />
        </IconButton>
        <button type="button" className="sn-endsum__line" aria-expanded={false} aria-label={`${t('from')} ${from.full}, ${t('to')} ${to.full}`} onClick={() => setEndpointsOpen(true)}>
          <span className="sn-endsum__name">{from.short}</span>
          <ArrowRight size={15} strokeWidth={2.6} aria-hidden className="flex-none" />
          <span className="sn-endsum__name" data-end="to">
            {to.short}
          </span>
        </button>
        <IconButton label={t('swap')} onClick={swapEndpoints}>
          <ArrowUpDown size={20} strokeWidth={2.3} aria-hidden />
        </IconButton>
      </div>
    );

  return (
    <div className="sn-endpoints sn-material sn-swap sn-swap--down">
      <IconButton label={t('back')} onClick={back}>
        <ChevronLeft size={24} strokeWidth={2.4} aria-hidden />
      </IconButton>
      <div className="sn-endpoints__rows">
        <div className="sn-endpoints__row-wrap">
          <button type="button" className="sn-endpoints__row flex-1" onClick={() => openSearch('from')}>
            <span className="sn-endpoints__dot" data-kind="from" aria-hidden="true" />
            <span className="sn-endpoints__label">{t('from')}</span>
            <span className="sn-endpoints__name" data-empty={!from}>
              {from?.full ?? t('chooseOrigin')}
            </span>
          </button>
          <IconButton label={t('pickOnMap')} className="sn-icon-btn--sm" onClick={() => startMapPick('from')}>
            <MapPin size={16} strokeWidth={2.3} color="var(--sn-color-brand)" aria-hidden />
          </IconButton>
        </div>
        <div className="sn-endpoints__row-wrap sn-endpoints__row-wrap--sep">
          <button type="button" className="sn-endpoints__row flex-1" onClick={() => openSearch('to')}>
            <span className="sn-endpoints__dot" data-kind="to" aria-hidden="true" />
            <span className="sn-endpoints__label">{t('to')}</span>
            <span className="sn-endpoints__name" data-empty={!to}>
              {to?.full ?? t('chooseDestination')}
            </span>
          </button>
        </div>
      </div>
      {foldable && hasRoute ? (
        <button type="button" className="sn-endpoints__done" onClick={() => setEndpointsOpen(false)}>
          {t('done')}
        </button>
      ) : (
        <IconButton label={t('swap')} onClick={swapEndpoints} disabled={!routeTo}>
          <ArrowUpDown size={20} strokeWidth={2.3} aria-hidden />
        </IconButton>
      )}
    </div>
  );
}

export function NavGlyphIcon({ glyph, size = 32 }: { glyph: RustNavGlyph; size?: number }) {
  const sw = size >= 24 ? 2.5 : 2.3;
  switch (glyph) {
    case 'turn_left':
      return <CornerUpLeft size={size} strokeWidth={sw} aria-hidden />;
    case 'turn_right':
      return <CornerUpRight size={size} strokeWidth={sw} aria-hidden />;
    case 'slight_left':
      return <ArrowUpLeft size={size} strokeWidth={sw} aria-hidden />;
    case 'slight_right':
      return <ArrowUpRight size={size} strokeWidth={sw} aria-hidden />;
    case 'u_turn':
      return <Undo2 size={size} strokeWidth={sw} aria-hidden />;
    case 'elevator_up':
    case 'escalator_up':
    case 'stairs_up':
    case 'ramp_up':
      return <ArrowUp size={size} strokeWidth={sw} aria-hidden />;
    case 'elevator_down':
    case 'escalator_down':
    case 'stairs_down':
    case 'ramp_down':
      return <ArrowDown size={size} strokeWidth={sw} aria-hidden />;
    case 'moving_walkway':
      return <MoveRight size={size} strokeWidth={sw} aria-hidden />;
    case 'gate':
      return <DoorOpen size={size} strokeWidth={sw} aria-hidden />;
    case 'arrive':
      return <Flag size={size} strokeWidth={sw} aria-hidden />;
    case 'warning':
      return <TriangleAlert size={size} strokeWidth={sw} aria-hidden />;
    case 'start':
    case 'continue':
    default:
      return <ArrowUp size={size} strokeWidth={sw} aria-hidden />;
  }
}

function TransitionCueStrip({ transition }: { transition: RustTransitionState }) {
  const { t, lang } = useT();
  const doorExit = transition.door?.exit;
  const doorHint =
    doorExit === 'rear'
      ? t('navDoorRear')
      : doorExit === 'front'
        ? t('navDoorFront')
        : doorExit === 'left'
          ? t('navDoorLeft')
          : doorExit === 'right'
            ? t('navDoorRight')
            : null;
  const isWrongStop = transition.stage === 'wrong_stop';
  const stageBadge =
    isWrongStop && transition.observed_stop
      ? formatStr('wrongStopBadge', lang, {
          observed: transition.observed_stop.short_name,
          target: transition.to.short_name,
        })
      : `${transition.from.short_name} → ${transition.to.short_name}`;

  return (
    <div className="sn-banner__transition" data-stage={transition.stage}>
      <span className="sn-banner__tr-floors sn-sign">{stageBadge}</span>
      {transition.stops.length > 0 && (
        <span className="sn-banner__stops" aria-hidden="true">
          {transition.stops.map((stop) => {
            const isTarget = stop === transition.to.short_name;
            const isObserved = stop === transition.observed_stop?.short_name;
            return (
              <span
                key={stop}
                className="sn-banner__stop"
                data-target={isTarget || undefined}
                data-observed={isObserved || undefined}
              >
                {stop}
              </span>
            );
          })}
        </span>
      )}
      {doorHint && <span className="sn-banner__door">{doorHint}</span>}
    </div>
  );
}

function BannerSidecarThumb({ poiId }: { poiId: string | undefined }) {
  const station = useApp((s) => s.station);
  const storeProfiles = useApp((s) => s.storeProfiles);
  const poi = poiId ? station.pois.find((p) => p.id === poiId) : undefined;
  const store = poi ? matchStoreProfile(poi, storeProfiles) : undefined;
  const heroSrc = useStoreHeroSrc(store);
  if (!store || !storeSections(store).hero || !heroSrc) return null;
  return <img src={heroSrc} alt="" aria-hidden="true" className="sn-banner__thumb" />;
}

/**
 * Landmark-first active navigation banner driven solely by Rust `NavState.banner`:
 * glyph (+ chained secondary glyph), crisp numeric countdown, landmark primary line,
 * Japanese physical-signage second line (`anchor_ja`) under non-Japanese locales,
 * lookahead cue, and transition stage / stop strip / door hint.
 */
export function NavBanner() {
  const { t, lang } = useT();
  const active = useActiveRoute();
  const stepIndex = useApp((s) => s.stepIndex);
  const routeTo = useApp((s) => s.routeTo);
  const voicePref = useApp((s) => s.voicePref);
  const rustNav = useSyncExternalStore(subscribeRustNavState, getRustNavState, () => null);
  const cueAnnouncement = useSyncExternalStore(subscribeCueAnnouncement, getCueAnnouncement, () => null);
  // A blocked trip (ADR-05) has no route, but the core's banner still says what happened.
  if (!active && rustNav?.phase.kind !== 'blocked') return null;

  const currentStep = active?.route.steps[Math.min(stepIndex, active.route.steps.length - 1)];
  const destPoiId = routeTo && routeTo !== 'here' && routeTo !== 'map' ? routeTo : undefined;

  if (rustNav) {
    const { banner, transition } = rustNav;
    const thumbPoiId =
      banner.anchors[0] ??
      currentStep?.landmarkPoiId ??
      (rustNav.phase.kind === 'arrived' || currentStep?.kind === 'arrive' ? destPoiId : undefined);
    const tone = banner.tone;
    const countdownLabel =
      banner.countdown_m != null
        ? banner.countdown_m === 0
          ? t('navNow')
          : `${banner.approximate ? '~' : ''}${formatMetres(banner.countdown_m)}`
        : null;
    const showAnchorJa =
      Boolean(banner.anchor_ja) &&
      lang !== 'ja' &&
      banner.anchor_ja !== banner.primary.text;

    const promptAnnouncement = (() => {
      switch (rustNav.prompt?.kind) {
        case 'reroute_offer':
          return t('navAcceptReroute');
        case 'wrong_floor':
          return t('navWrongFloor');
        case 'elevator_wait_alternative':
          return t('navTakeStairsAlt');
        case 'step_free_blocked':
          return t('navStepFreeBlocked');
        case 'no_route':
          return t('navNoRouteTripTitle');
        case 'fix_position':
          return t('navFixPosition');
        case 'confirm_arrival':
          return t('navConfirmArrival');
        default:
          return null;
      }
    })();
    const wrongStopAnnouncement =
      transition?.stage === 'wrong_stop' && transition.observed_stop
        ? formatStr('wrongStopBadge', lang, {
            observed: transition.observed_stop.short_name,
            target: transition.to.short_name,
          })
        : null;
    // Dedicated polite live region: omits `countdown_m` so screen readers never chatter on distance ticks.
    // Active when voicePref === 'off'; when voice is enabled, CueDispatcher routes speech or ARIA cue announcements.
    const liveAnnouncement =
      voicePref === 'off'
        ? [banner.primary.text, wrongStopAnnouncement, promptAnnouncement].filter(Boolean).join(' · ')
        : '';

    return (
      <div className="sn-banner" data-tone={tone}>
        <div
          className="sr-only"
          role="alert"
          aria-live="assertive"
          aria-atomic="true"
          data-testid="nav-cue-announcer-assertive"
        >
          {voicePref !== 'off' && cueAnnouncement?.priority === 'assertive' ? cueAnnouncement.text : ''}
        </div>
        <div
          className="sr-only"
          role="status"
          aria-live="polite"
          aria-atomic="true"
          data-testid="nav-cue-announcer-polite"
        >
          {voicePref === 'off'
            ? liveAnnouncement
            : cueAnnouncement?.priority === 'polite'
              ? cueAnnouncement.text
              : ''}
        </div>
        <div className="sn-banner__glyph" aria-hidden="true">
          <NavGlyphIcon glyph={banner.glyph} size={34} />
          {banner.chained && (
            <span className="sn-banner__chained">
              <NavGlyphIcon glyph={banner.chained} size={18} />
            </span>
          )}
        </div>
        <div key={`${banner.primary.text}:${banner.glyph}`} className="sn-swap min-w-0 flex-1">
          {countdownLabel && (
            <div className="sn-banner__countdown sn-sign">{countdownLabel}</div>
          )}
          <div className="sn-banner__title sn-clamp-2" lang={banner.primary.lang}>
            {banner.primary.text}
          </div>
          {showAnchorJa && (
            <div className="sn-banner__anchor-ja sn-clamp-1" lang="ja">
              {banner.anchor_ja}
            </div>
          )}
          {banner.lookahead && (
            <div className="sn-banner__lookahead" lang={banner.lookahead.text.lang}>
              <NavGlyphIcon glyph={banner.lookahead.glyph} size={14} />
              <span className="sn-clamp-1">{banner.lookahead.text.text}</span>
            </div>
          )}
          {transition && <TransitionCueStrip transition={transition} />}
        </div>
        <BannerSidecarThumb poiId={thumbPoiId} />
      </div>
    );
  }

  // Brief fallback on the very first frame before `nav.start` resolves.
  if (!active) return null;
  const { steps } = active.route;
  const step = steps[Math.min(stepIndex, steps.length - 1)];
  const next = steps[stepIndex + 1];
  const tone = step.kind === 'arrive' ? 'success' : active.tone;
  const fallbackTitle = t(step.title);
  return (
    <div className="sn-banner" data-tone={tone}>
      <div className="sr-only" role="status" aria-live="polite" aria-atomic="true">
        {fallbackTitle}
      </div>
      <StepIcon step={step} size={34} />
      <div key={stepIndex} className="sn-swap min-w-0 flex-1">
        <div className="sn-banner__title sn-clamp-2">{fallbackTitle}</div>
        <div className="sn-banner__detail">
          {step.icOnly && <Pill tone="ic">{t('icOnly')}</Pill>}
          {step.kind === 'arrive' ? t('arrived') : step.detail ? t(step.detail) : next ? `${t('then')}: ${t(next.title)}` : ''}
        </div>
      </div>
    </div>
  );
}

/** Phone top chrome. On desktop the sidebar carries all of this instead. */
export function TopBar() {
  const mode = useApp((s) => s.mode);
  const mapPick = useApp((s) => s.mapPick);
  const card = mapPick ? <MapPickBanner /> : mode === 'nav' ? <NavBanner /> : mode === 'route' ? <Endpoints foldable /> : null;
  return (
    <header>
      {card ? (
        <div className="sn-top" data-sn-obstacle>
          {card}
        </div>
      ) : (
        <CornerChrome />
      )}
    </header>
  );
}
