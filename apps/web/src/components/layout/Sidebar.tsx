import { ChevronDown, ChevronLeft, ChevronRight, Menu } from 'lucide-react';
import { useEffect, useRef, type ReactNode } from 'react';
import { useT } from '../../i18n/index.ts';
import { DEV_TOOLS } from '../../state/devTools.ts';
import { useApp } from '../../state/store.ts';
import { useJourney } from '../../state/journey.ts';
import { DemoWalkPanel } from '../chrome/DemoWalkPanel.tsx';
import { OpsPanel, StationSwitcher, useElevatorStatus } from '../chrome/OpsPanel.tsx';
import { Endpoints, EvStatus, MapPickBanner, NavBanner, useStationLabel } from '../chrome/TopBar.tsx';
import { SheetSearchBar } from '../sheets/SheetSearchBar.tsx';
import { IconButton } from '../ui/IconButton.tsx';

/**
 * Desktop (≥ 768px): one panel, flush to the top, left and bottom of the window, with a
 * single hairline on its right. No floating card, no detents, no drag handle.
 *
 *   station · elevator status · language · menu
 *   search field        — or the route endpoints, or the live guidance banner
 *   the active view     — Home / Search / Category / Detail / Route / Guidance
 *
 * It collapses to nothing by sliding off the left edge (a transform, so nothing reflows);
 * the map camera glides its left padding to match and the station stays centred.
 */
export function Sidebar({ header, body, contentKey }: { header: ReactNode; body: ReactNode; contentKey: string }) {
  const { t, locale } = useT();
  const mode = useApp((s) => s.mode);
  const mapPick = useApp((s) => s.mapPick);
  const collapsed = useApp((s) => s.sidebarCollapsed);
  const opsOpen = useApp((s) => s.opsOpen);
  const demoBundles = useApp((s) => s.demoBundles);
  const { setSidebarCollapsed, setOpsOpen, setLocale, setMenuOpen } = useApp.getState();
  const { elevators, down } = useElevatorStatus();
  const stationLabel = useStationLabel();
  const hasStations = demoBundles.length > 0;
  // Without dev tools the ops panel holds only the station switcher.
  const canOpenOps = hasStations || DEV_TOOLS;
  const scrollRef = useRef<HTMLDivElement>(null);

  // A new view starts at its top.
  useEffect(() => {
    scrollRef.current?.scrollTo({ top: 0 });
  }, [contentKey]);

  const scrollingHeader = mode === 'home' || mode === 'detail';
  const journey = useJourney(s => s.busy || !!s.state || s.error);
  const lead = journey ? null : mapPick ? <MapPickBanner /> : mode === 'nav' ? <NavBanner /> : mode === 'route' ? <Endpoints /> : mode === 'home' || mode === 'search' ? <SheetSearchBar /> : null;

  return (
    <aside className="sn-sidebar" data-collapsed={collapsed} data-sn-obstacle aria-label={t('sheetLabel')}>
      <div className="sn-sidebar__panel" inert={collapsed}>
        <header className="sn-sidebar__head">
          <button
            type="button"
            className="sn-sidebar__station-btn"
            aria-expanded={canOpenOps ? opsOpen : undefined}
            aria-controls={canOpenOps ? 'sn-sidebar-ops' : undefined}
            aria-label={hasStations ? `${stationLabel} — ${t('switchStation')}` : DEV_TOOLS ? `${stationLabel} — ${t('opsDemo')}` : stationLabel}
            onClick={() => canOpenOps && setOpsOpen(!opsOpen)}
          >
            <span className="sn-brandmark" aria-hidden="true" />
            <span className="sn-sidebar__station truncate">{stationLabel}</span>
            {hasStations && elevators.length === 0 && (
              <ChevronDown size={13} strokeWidth={2.5} className="sn-chev" data-open={opsOpen} aria-hidden />
            )}
          </button>
          {elevators.length > 0 && !DEV_TOOLS && (
            <span className="sn-sidebar__status">
              <EvStatus down={down.length} />
            </span>
          )}
          {elevators.length > 0 && DEV_TOOLS && (
            <button
              type="button"
              className="sn-sidebar__status sn-hit"
              aria-expanded={opsOpen}
              aria-controls="sn-sidebar-ops"
              aria-label={`${down.length ? `${t('evStatusOut')} ${down.length}` : t('evStatusOk')} — ${t('opsDemo')}`}
              onClick={() => setOpsOpen(!opsOpen)}
            >
              <EvStatus down={down.length} />
              <ChevronDown size={13} strokeWidth={2.5} className="sn-chev" data-open={opsOpen} aria-hidden />
            </button>
          )}
          <button type="button" className="sn-lang sn-hit" lang={locale === 'ja' ? 'en' : 'ja'} aria-label={t('switchLang')} onClick={() => setLocale(locale === 'ja' ? 'en' : 'ja')}>
            {locale === 'ja' ? 'EN' : '日本語'}
          </button>
          <IconButton label={t('menu')} className="sn-icon-btn--sm" onClick={() => setMenuOpen(true)}>
            <Menu size={20} strokeWidth={2.3} aria-hidden />
          </IconButton>
        </header>

        {opsOpen && canOpenOps && (
          <div id="sn-sidebar-ops" className="sn-sidebar__ops sn-swap sn-swap--down">
            {hasStations && (
              <>
                <div className="sn-sec__title mb-1.5">{t('switchStation')}</div>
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

        {lead && <div className="sn-sidebar__lead">{lead}</div>}
        {/* Home and Detail scroll their headers with the body so rich hero photos and CTAs
            never clip on short windows. Every other view keeps its header pinned. */}
        {!scrollingHeader && (
          <div key={mode} className="sn-sidebar__fixed">
            {header}
          </div>
        )}
        <div ref={scrollRef} className="sn-sidebar__scroll">
          <div key={mode} className="sn-swap">
            {scrollingHeader && header}
            {body}
          </div>
        </div>
      </div>

      <button
        type="button"
        className="sn-sidebar__toggle"
        data-sn-obstacle
        aria-expanded={!collapsed}
        aria-label={collapsed ? t('expandPanel') : t('collapsePanel')}
        onClick={() => setSidebarCollapsed(!collapsed)}
      >
        {collapsed ? <ChevronRight size={16} strokeWidth={2.6} aria-hidden /> : <ChevronLeft size={16} strokeWidth={2.6} aria-hidden />}
      </button>
    </aside>
  );
}
