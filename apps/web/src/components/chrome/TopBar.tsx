import { ArrowLeft, ArrowUpDown, ChevronDown, MapPin, Menu, RotateCcw, X } from 'lucide-react';
import { useEffect, useRef } from 'react';
import { formatMetres } from '../../domain/format.ts';
import { StepIcon } from '../../icons/index.tsx';
import { useT } from '../../i18n/index.ts';
import { floorShort, HERE_NAME, mapPinName, useActiveRoute } from '../../state/derived.ts';
import { useApp } from '../../state/store.ts';
import { IconButton } from '../ui/IconButton.tsx';
import { Pill } from '../ui/Pill.tsx';
import { Switch } from '../ui/Switch.tsx';

/**
 * Minimal floating corner chrome: leaves the entire top edge of the sunlit 2D/3D map open.
 * Top-left: compact station badge + live EV status pill (toggles inline Ops/EV-outage popover).
 * Top-right: EN/日本語 toggle + Menu drawer button (.knznav loader & fixture exporter).
 */
function CornerChrome() {
  const { t, locale } = useT();
  const station = useApp((s) => s.station);
  const blocked = useApp((s) => s.blocked);
  const opsOpen = useApp((s) => s.opsOpen);
  const { setLocale, setMenuOpen, setOpsOpen, toggleBlocked, resetDemo } = useApp.getState();
  const popoverRef = useRef<HTMLDivElement>(null);

  const elevators = station.pois.filter((p) => p.category === 'elevator' && p.connectorId);
  const down = elevators.filter((p) => blocked.includes(p.connectorId!));
  const stationLabel = `${station.meta.name[locale]}${locale === 'ja' && station.meta.source === 'synthetic' ? '駅' : ''}`;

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
      <div className="sn-corner-left" ref={popoverRef}>
        <button
          type="button"
          className="sn-station-pill sn-material"
          aria-expanded={opsOpen}
          aria-haspopup="dialog"
          aria-label={`${stationLabel} · ${down.length ? `${t('evStatusOut')} ${down.length}` : t('evStatusOk')}`}
          onClick={() => setOpsOpen(!opsOpen)}
        >
          <span className="sn-station-pill__brand" aria-hidden="true" />
          <span className="sn-station-pill__name sn-clamp-1">{stationLabel}</span>
          {elevators.length > 0 && (
            <>
              <span className="sn-station-pill__sep" aria-hidden="true" />
              <span className="sn-station-pill__ev sn-num" data-tone={down.length ? 'danger' : 'ok'}>
                <i aria-hidden="true" />
                {down.length ? `${t('evStatusOut')} ${down.length}` : t('evStatusOk')}
              </span>
              <ChevronDown
                size={13}
                strokeWidth={2.5}
                className="sn-station-pill__chev"
                data-open={opsOpen}
                aria-hidden
              />
            </>
          )}
        </button>

        {opsOpen && elevators.length > 0 && (
          <div className="sn-ops-popover sn-swap sn-swap--down" role="dialog" aria-label={t('opsDemo')}>
            <div className="flex items-center justify-between gap-2 pb-2">
              <div className="min-w-0">
                <div className="sn-row__title">{t('facilityStatus')}</div>
                <div className="sn-sub sn-num">
                  {t('elevatorCount')} {elevators.length - down.length}/{elevators.length} {t('inService')}
                </div>
              </div>
              <div className="flex items-center gap-1">
                {down.length > 0 && (
                  <button type="button" className="sn-link" onClick={resetDemo}>
                    <RotateCcw size={12} strokeWidth={2.4} aria-hidden />
                    {t('resetDemo')}
                  </button>
                )}
                <IconButton label={t('close')} variant="soft" className="sn-icon-btn--sm" onClick={() => setOpsOpen(false)}>
                  <X size={16} strokeWidth={2.4} aria-hidden />
                </IconButton>
              </div>
            </div>
            <p className="sn-sub m-0 mb-2">{t('opsHint')}</p>
            <div className="sn-ops-popover__list">
              {elevators.map((p) => {
                const out = blocked.includes(p.connectorId!);
                return (
                  <div key={p.id} className="sn-opsrow sn-opsrow--compact">
                    <span className="sn-statuscard__dot" data-tone={out ? 'danger' : 'ok'} aria-hidden="true" />
                    <span className="flex-1 min-w-0">
                      <span className="sn-row__title sn-num block">{p.connectorId}</span>
                      <span className="sn-sub sn-num">
                        {p.serves?.map((id) => floorShort(station, id)).join(' · ')} · {out ? t('outOfService') : t('inService')}
                      </span>
                    </span>
                    <Switch checked={out} onChange={() => toggleBlocked(p.connectorId!)} label={`${p.connectorId} ${t('outOfService')}`} />
                  </div>
                );
              })}
            </div>
          </div>
        )}
      </div>

      <div className="sn-corner-right">
        <button
          type="button"
          className="sn-corner-lang sn-material sn-hit"
          aria-label={t('switchLang')}
          onClick={() => setLocale(locale === 'ja' ? 'en' : 'ja')}
        >
          {locale === 'ja' ? 'EN' : '日本語'}
        </button>
        <IconButton label={t('menu')} className="sn-corner-menu sn-material" onClick={() => setMenuOpen(true)}>
          <Menu size={20} strokeWidth={2.3} aria-hidden />
        </IconButton>
      </div>
    </div>
  );
}

function MapPickBanner() {
  const { t } = useT();
  const mapPick = useApp((s) => s.mapPick);
  const cancelMapPick = useApp((s) => s.cancelMapPick);
  if (!mapPick) return null;
  return (
    <div className="sn-top sn-top--card">
      <div className="sn-pick-banner sn-swap sn-swap--down" role="status" aria-live="polite">
        <MapPin size={19} strokeWidth={2.4} aria-hidden className="flex-none" />
        <span className="flex-1 min-w-0 sn-clamp-2">{mapPick === 'from' ? t('pickOriginPrompt') : t('pickDestPrompt')}</span>
        <button type="button" className="sn-pick-banner__cancel" onClick={cancelMapPick}>
          {t('cancel')}
        </button>
      </div>
    </div>
  );
}

function Endpoints() {
  const { t, locale } = useT();
  const station = useApp((s) => s.station);
  const routeFrom = useApp((s) => s.routeFrom);
  const routeTo = useApp((s) => s.routeTo);
  const mapPin = useApp((s) => s.mapPin);
  const { back, openSearch, startMapPick, swapEndpoints } = useApp.getState();

  const resolveName = (ep: typeof routeFrom | null) => {
    if (!ep) return null;
    if (ep === 'here') return HERE_NAME;
    if (ep === 'map' && mapPin) return mapPinName(station, mapPin.levelId);
    return station.pois.find((p) => p.id === ep)?.name ?? null;
  };
  const from = resolveName(routeFrom) ?? HERE_NAME;
  const to = resolveName(routeTo);

  return (
    <div className="sn-top sn-top--card">
      <div className="sn-endpoints sn-swap sn-swap--down">
        <IconButton label={t('back')} onClick={back}>
          <ArrowLeft size={22} strokeWidth={2.3} aria-hidden />
        </IconButton>
        <div className="sn-endpoints__rows">
          <div className="sn-endpoints__row-wrap">
            <button type="button" className="sn-endpoints__row flex-1" onClick={() => openSearch('from')}>
              <span className="sn-endpoints__dot" data-kind="from" aria-hidden="true" />
              <span className="sn-endpoints__label">{t('from')}</span>
              <span className="sn-endpoints__name">{from[locale]}</span>
            </button>
            <IconButton label={t('pickOnMap')} className="sn-icon-btn--sm" onClick={() => startMapPick('from')}>
              <MapPin size={16} strokeWidth={2.3} color="var(--sn-color-brand)" aria-hidden />
            </IconButton>
          </div>
          <div className="sn-endpoints__row-wrap sn-endpoints__row-wrap--sep">
            <button type="button" className="sn-endpoints__row flex-1" onClick={() => openSearch('to')}>
              <span className="sn-endpoints__dot" data-kind="to" aria-hidden="true" />
              <span className="sn-endpoints__label">{t('to')}</span>
              <span className="sn-endpoints__name" style={{ color: to ? undefined : 'var(--sn-color-ink-3)' }}>
                {to ? to[locale] : t('chooseDestination')}
              </span>
            </button>
          </div>
        </div>
        <IconButton label={t('swap')} onClick={swapEndpoints} disabled={!routeTo} style={{ opacity: !routeTo ? 0.3 : 1 }}>
          <ArrowUpDown size={20} strokeWidth={2.3} aria-hidden />
        </IconButton>
      </div>
    </div>
  );
}

/** The maneuver you are on right now — the only thing that should need reading while walking. */
function NavBanner() {
  const { t } = useT();
  const active = useActiveRoute();
  const stepIndex = useApp((s) => s.stepIndex);
  if (!active) return null;
  const { steps } = active.route;
  const step = steps[Math.min(stepIndex, steps.length - 1)];
  const next = steps[stepIndex + 1];
  const tone = step.kind === 'arrive' ? 'arrive' : active.tone === 'stepfree' ? 'stepfree' : 'route';
  return (
    <div className="sn-top sn-top--card">
      <div className="sn-banner" data-tone={tone} role="status" aria-live="polite">
        <div className="sn-banner__icon">
          <StepIcon step={step} size={28} />
        </div>
        {/* keyed: each new maneuver slides in instead of the text snapping */}
        <div key={stepIndex} className="sn-swap min-w-0">
          <div className="sn-banner__title sn-clamp-2">{t(step.title)}</div>
          <div className="sn-banner__detail">
            {step.icOnly && <Pill tone="ic">{t('icOnly')}</Pill>}
            {step.kind === 'arrive' ? t('arrived') : step.detail ? t(step.detail) : next ? `${t('then')}: ${t(next.title)}` : ''}
          </div>
        </div>
        {step.distanceM > 0 && step.kind !== 'elevator' && (
          <div key={`d${stepIndex}`} className="sn-banner__dist sn-num sn-swap">
            {formatMetres(step.distanceM)}
          </div>
        )}
      </div>
    </div>
  );
}

export function TopBar() {
  const mode = useApp((s) => s.mode);
  const mapPick = useApp((s) => s.mapPick);
  if (mapPick) return <header><MapPickBanner /></header>;
  if (mode === 'nav') return <header><NavBanner /></header>;
  if (mode === 'route') return <header><Endpoints /></header>;
  return <header><CornerChrome /></header>;
}
