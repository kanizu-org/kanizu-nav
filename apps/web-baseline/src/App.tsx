import { useCallback, useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react';
import { DropOverlay } from './components/chrome/DropOverlay.tsx';
import { AreaTitle, QuickLinks, SearchBar } from './components/chrome/Header.tsx';
import { NavCard } from './components/chrome/NavCard.tsx';
import { Dialogs, Toast } from './components/chrome/Overlays.tsx';
import { SearchPanel } from './components/chrome/SearchPanel.tsx';
import { MapControlsPc, MapControlsSp } from './components/map/MapControls.tsx';
import { MarkersLayer } from './components/map/MarkersLayer.tsx';
import { StationCanvas } from './components/map/StationCanvas.tsx';
import { MySpots } from './components/screens/MySpots.tsx';
import { Settings } from './components/screens/Settings.tsx';
import { CategoriesBody, CategoriesHeader } from './components/sheets/CategoriesSheet.tsx';
import { DetailBody, DetailHeader } from './components/sheets/DetailSheet.tsx';
import { HomeBody, HomeTitle } from './components/sheets/HomeSheet.tsx';
import { ResultsBody, ResultsHeader } from './components/sheets/ResultsSheet.tsx';
import { RouteBody, RouteHeader } from './components/sheets/RouteSheet.tsx';
import { BottomSheet, type SheetMetrics } from './components/ui/BottomSheet.tsx';
import { Icon } from './icons/Icon.tsx';
import { useT } from './i18n/index.ts';
import { useIsDesktop } from './lib/useIsDesktop.ts';
import { engineRef } from './scene/engineRef.ts';
import { useApp, type SheetMode } from './state/store.ts';

interface Content {
  header: ReactNode;
  body: ReactNode;
  /** Pixels of the body on show at the lowest detent. */
  peekBody: number;
}

/** Height of the home sheet's card rail at rest: the design's 220 px "information" detent. */
const HOME_RAIL = 152;

function useContent(mode: SheetMode): Content {
  switch (mode) {
    case 'categories':
      return { header: <CategoriesHeader />, body: <CategoriesBody />, peekBody: 0 };
    case 'results':
      return { header: <ResultsHeader />, body: <ResultsBody />, peekBody: 0 };
    case 'detail':
      return { header: <DetailHeader />, body: <DetailBody />, peekBody: 0 };
    case 'route':
      return { header: <RouteHeader />, body: <RouteBody />, peekBody: 0 };
    default:
      return { header: <HomeTitle />, body: <HomeBody />, peekBody: HOME_RAIL };
  }
}

const announceLayout = () => window.dispatchEvent(new Event('stanavi:layout'));

function SpLayout() {
  const { t } = useT();
  const mode = useApp((s) => s.mode);
  const detent = useApp((s) => s.detent);
  const searching = useApp((s) => s.searching);
  const selectedPoiId = useApp((s) => s.selectedPoiId);
  const resultsFor = useApp((s) => s.resultsFor);
  const content = useContent(mode);
  const hdrRef = useRef<HTMLElement>(null);
  const [hdrHeight, setHdrHeight] = useState(142);
  const hdrHRef = useRef(142);
  const target = useRef(0);

  const pad = useCallback(() => engineRef.current?.setPadding(hdrHRef.current, target.current, 0, 0), []);

  useLayoutEffect(() => {
    const el = hdrRef.current;
    if (!el) return;
    const read = () => {
      const h = el.offsetHeight;
      if (h > 0) {
        hdrHRef.current = h;
        setHdrHeight((prev) => (prev === h ? prev : h));
      }
      document.documentElement.style.setProperty('--hdr-h', `${h}px`);
      pad();
      announceLayout();
    };
    read();
    const ro = new ResizeObserver(read);
    ro.observe(el);
    return () => ro.disconnect();
  }, [pad]);

  const onMove = useCallback((visible: number, m: SheetMetrics) => {
    const root = document.documentElement;
    // Floating controls ride the sheet up to half open, then let it pass over them.
    root.style.setProperty('--sheet-visible', `${Math.min(visible, m.half).toFixed(1)}px`);
    root.style.setProperty('--ctl-fade', visible > m.half + 24 ? '0' : '1');
    announceLayout();
  }, []);
  const onTarget = useCallback(
    (visible: number, m: SheetMetrics) => {
      target.current = Math.min(visible, m.half);
      pad();
    },
    [pad],
  );

  const showQuick = mode === 'home' || mode === 'categories';
  return (
    <>
      <header ref={hdrRef} className="hdr" data-obstacle data-route={mode === 'route' && !searching}>
        {searching ? (
          <SearchBar />
        ) : mode === 'route' ? (
          <NavCard />
        ) : (
          <>
            <AreaTitle />
            <SearchBar />
            {showQuick && <QuickLinks />}
          </>
        )}
      </header>
      <MapControlsSp />
      <BottomSheet
        detent={detent}
        onDetentChange={useApp.getState().setDetent}
        topInset={hdrHeight + 8}
        header={content.header}
        peekBody={content.peekBody}
        contentKey={`${mode}:${selectedPoiId ?? ''}:${resultsFor ? JSON.stringify(resultsFor) : ''}`}
        label={t('sheetLabel')}
        handleLabel={t('sheetHandle')}
        onMove={onMove}
        onTarget={onTarget}
      >
        {content.body}
      </BottomSheet>
      {searching && (
        <div className="searchscreen">
          <SearchPanel />
        </div>
      )}
    </>
  );
}

function PcLayout() {
  const { t } = useT();
  const mode = useApp((s) => s.mode);
  const searching = useApp((s) => s.searching);
  const collapsed = useApp((s) => s.panelCollapsed);
  const content = useContent(mode);
  const hasPanel = searching || mode !== 'home';
  const open = hasPanel && !collapsed;

  useEffect(() => {
    engineRef.current?.setPadding(0, 0, open ? 392 : 0, 0);
    announceLayout();
  }, [open]);

  return (
    <>
      <aside className="pc" data-open={open}>
        <header className="hdr hdr--pc" data-obstacle>
          <AreaTitle pc />
          {mode === 'route' && !searching ? (
            <NavCard />
          ) : (
            <>
              <SearchBar />
              <QuickLinks pc />
            </>
          )}
        </header>
        {open && (
          <section className="pc__panel" data-obstacle aria-label={t('sheetLabel')}>
            {searching ? (
              <SearchPanel />
            ) : (
              <>
                <div className="pc__head">{content.header}</div>
                <div className="pc__scroll">{content.body}</div>
              </>
            )}
          </section>
        )}
        {hasPanel && (
          <button type="button" className="pc__tab" data-obstacle aria-label={t(collapsed ? 'panelOpen' : 'panelClose')} title={t(collapsed ? 'panelOpen' : 'panelClose')} onClick={() => useApp.getState().setPanelCollapsed(!collapsed)}>
            <Icon name={collapsed ? 'arrow_forward' : 'arrow_back'} size={20} />
          </button>
        )}
      </aside>
      <MapControlsPc />
    </>
  );
}

export function App() {
  const desktop = useIsDesktop();
  const screen = useApp((s) => s.screen);
  const { t } = useT();

  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || e.defaultPrevented) return;
      const s = useApp.getState();
      if (s.dialog || s.searching) return; // those own their Escape
      if (s.screen || s.mode !== 'home') s.back();
    };
    document.addEventListener('keydown', key);
    return () => document.removeEventListener('keydown', key);
  }, []);

  return (
    <div className="app" data-layout={desktop ? 'pc' : 'sp'}>
      <main className="map" aria-label={t('mapLabel')}>
        <StationCanvas />
        <MarkersLayer />
      </main>
      {desktop ? <PcLayout /> : <SpLayout />}
      {screen === 'settings' && <Settings />}
      {screen === 'myspots' && <MySpots />}
      <Toast />
      <Dialogs />
      <DropOverlay />
    </div>
  );
}
