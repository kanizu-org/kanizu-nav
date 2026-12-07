import { ArrowRight, ArrowUpDown, ChevronDown, ChevronLeft, MapPin, Menu, X } from 'lucide-react';
import { useEffect, useRef } from 'react';
import { formatMetres } from '../../domain/format.ts';
import { markerLabel } from '../../domain/labels.ts';
import { StepIcon } from '../../icons/index.tsx';
import { pickL10n, useT } from '../../i18n/index.ts';
import { HERE_NAME, mapPinName, useActiveRoute, useHasPosition } from '../../state/derived.ts';
import { useApp, type MapPin as MapPinData, type RouteEndpoint } from '../../state/store.ts';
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
          aria-expanded={opsOpen}
          aria-haspopup="dialog"
          aria-label={stationAriaLabel}
          onClick={() => setOpsOpen(!opsOpen)}
        >
          <span className="sn-brandmark" aria-hidden="true" />
          <span className="sn-station-pill__name sn-clamp-1">{stationLabel}</span>
          {elevators.length > 0 && (
            <>
              <span className="sn-station-pill__sep" aria-hidden="true" />
              <EvStatus down={down.length} />
            </>
          )}
          {(elevators.length > 0 || hasStations) && (
            <ChevronDown size={13} strokeWidth={2.5} className="sn-chev" data-open={opsOpen} aria-hidden />
          )}
        </button>

        {opsOpen && (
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
                <div className="sn-popover-sep" aria-hidden="true" />
                <div className="sn-sec__title mb-1">{t('opsDemo')}</div>
              </>
            )}
            <OpsPanel />
            <div className="sn-popover-sep" aria-hidden="true" />
            <div className="sn-sec__title mb-1">{t('demoWalkSimulator')}</div>
            <DemoWalkPanel onAction={() => setOpsOpen(false)} />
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
  const { locale, lang } = useT();
  const station = useApp((s) => s.station);
  const routeFrom = useApp((s) => s.routeFrom);
  const routeTo = useApp((s) => s.routeTo);
  const fromMapPin = useApp((s) => s.fromMapPin);
  const toMapPin = useApp((s) => s.toMapPin);
  const hasPosition = useHasPosition();
  const resolve = (ep: RouteEndpoint | null, pin: MapPinData | null): { full: string; short: string } | null => {
    if (!ep) return null;
    if (ep === 'here') return hasPosition ? { full: HERE_NAME[locale], short: HERE_NAME[locale] } : null;
    if (ep === 'map') {
      const name = pin ? mapPinName(station, pin.levelId)[locale] : null;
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

/** The maneuver you are on right now — the only thing that should need reading while walking. */
export function NavBanner() {
  const { t } = useT();
  const active = useActiveRoute();
  const stepIndex = useApp((s) => s.stepIndex);
  if (!active) return null;
  const { steps } = active.route;
  const step = steps[Math.min(stepIndex, steps.length - 1)];
  const next = steps[stepIndex + 1];
  const tone = step.kind === 'arrive' ? 'arrive' : active.tone;
  return (
    <div className="sn-banner" data-tone={tone} role="status" aria-live="polite">
      <StepIcon step={step} size={34} />
      {/* keyed: each new maneuver slides in instead of the text snapping */}
      <div key={stepIndex} className="sn-swap min-w-0">
        <div className="sn-banner__title sn-clamp-2">{t(step.title)}</div>
        <div className="sn-banner__detail">
          {step.icOnly && <Pill tone="ic">{t('icOnly')}</Pill>}
          {step.kind === 'arrive' ? t('arrived') : step.detail ? t(step.detail) : next ? `${t('then')}: ${t(next.title)}` : ''}
        </div>
      </div>
      {step.distanceM > 0 && step.kind !== 'elevator' && (
        <div key={`d${stepIndex}`} className="sn-banner__dist sn-sign sn-swap">
          {formatMetres(step.distanceM)}
        </div>
      )}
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
