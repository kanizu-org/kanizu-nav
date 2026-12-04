import { MotionConfig } from 'motion/react';
import { useCallback, useEffect, useRef, useSyncExternalStore, type ReactNode } from 'react';
import { Toaster } from 'sonner';
import { DropOverlay } from './components/chrome/DropOverlay.tsx';
import { MenuDrawer } from './components/chrome/MenuDrawer.tsx';
import { TopBar } from './components/chrome/TopBar.tsx';
import { FloorRail } from './components/map/FloorRail.tsx';
import { MapControls } from './components/map/MapControls.tsx';
import { MarkersLayer } from './components/map/MarkersLayer.tsx';
import { StationCanvas } from './components/map/StationCanvas.tsx';
import { CategoryBody, CategoryHeader } from './components/sheets/CategorySheet.tsx';
import { DetailBody, DetailHeader } from './components/sheets/DetailSheet.tsx';
import { HomeBody, HomeHeader } from './components/sheets/HomeSheet.tsx';
import { NavBody, NavHeader } from './components/sheets/NavSheet.tsx';
import { RouteBody, RouteHeader } from './components/sheets/RouteSheet.tsx';
import { SearchBody, SearchHeader } from './components/sheets/SearchSheet.tsx';
import { SheetSearchBar } from './components/sheets/SheetSearchBar.tsx';
import { BottomSheet, type SheetMetrics } from './components/ui/BottomSheet.tsx';
import { useT } from './i18n/index.ts';
import { engineRef } from './scene/engineRef.ts';
import { useActiveRoute } from './state/derived.ts';
import { useApp, type SheetMode } from './state/store.ts';

const WIDE = '(min-width: 820px)';
const wideQuery = typeof window !== 'undefined' ? window.matchMedia(WIDE) : null;
function useWide() {
  return useSyncExternalStore(
    (cb) => {
      wideQuery?.addEventListener('change', cb);
      return () => wideQuery?.removeEventListener('change', cb);
    },
    () => wideQuery?.matches ?? false,
    () => false,
  );
}

/** Height of the minimal floating top chrome above the sheet at "full", per mode. */
const TOP_INSET: Record<SheetMode, number> = { home: 64, search: 64, category: 64, detail: 64, route: 118, nav: 106 };
/** How much of the top of the map is covered by chrome — the camera keeps subjects below it. */
const TOP_PAD: Record<SheetMode, number> = { home: 64, search: 64, category: 64, detail: 64, route: 118, nav: 106 };

const RAIL_PAD = 68;

const SHEETS: Record<SheetMode, { header: ReactNode; body: ReactNode }> = {
  home: { header: <HomeHeader />, body: <HomeBody /> },
  search: { header: <SearchHeader />, body: <SearchBody /> },
  category: { header: <CategoryHeader />, body: <CategoryBody /> },
  detail: { header: <DetailHeader />, body: <DetailBody /> },
  route: { header: <RouteHeader />, body: <RouteBody /> },
  nav: { header: <NavHeader />, body: <NavBody /> },
};

export function App() {
  const { t } = useT();
  const mode = useApp((s) => s.mode);
  const detent = useApp((s) => s.detent);
  const mapPick = useApp((s) => s.mapPick);
  const setDetent = useApp((s) => s.setDetent);
  const contentKey = useApp((s) => `${s.mode}:${s.selectedPoiId ?? ''}:${s.category ?? ''}:${s.routeTo ?? ''}:${s.profile}`);
  const active = useActiveRoute();
  const wide = useWide();
  const rideRef = useRef<HTMLDivElement>(null);

  // Guidance can never outlive its route: if an outage removes it, fall back to the planner,
  // which explains why — it never quietly swaps in a different kind of route.
  useEffect(() => {
    if (mode === 'nav' && !active) useApp.setState({ mode: 'route', detent: 'half', playing: false, stepIndex: 0 });
  }, [mode, active]);

  // Deep link: ?poi=<uuid> opens that place — the same id the model, search and routing use.
  useEffect(() => {
    const id = new URLSearchParams(location.search).get('poi');
    if (id) useApp.getState().selectPoi(id);
  }, []);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const s = useApp.getState();
      if (e.key !== 'Escape' || s.menuOpen || s.opsOpen || (s.mode === 'home' && !s.mapPick) || (e.target as HTMLElement).tagName === 'INPUT') return;
      s.back();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);

  // Linked motion: the floating controls ride the sheet from the same per-frame value —
  // they never run a transition of their own that could drift out of step.
  const onMove = useCallback((visible: number, m: SheetMetrics) => {
    const el = rideRef.current;
    if (!el) return;
    const over = Math.min(1, Math.max(0, (visible - m.half) / 64));
    el.style.transform = `translate3d(0, ${-Math.min(visible, m.half + 64).toFixed(1)}px, 0)`;
    el.style.opacity = (1 - over).toFixed(3);
    el.style.visibility = over >= 1 ? 'hidden' : 'visible';
  }, []);

  const target = useRef({ visible: 180, half: 340 });
  const applyPadding = useCallback(() => {
    const s = useApp.getState();
    const { visible, half } = target.current;
    // right: the floor rail; left (wide screens): the sheet column
    if (wideQuery?.matches) engineRef.current?.setPadding(64, 0, 456, RAIL_PAD);
    else engineRef.current?.setPadding(TOP_PAD[s.mode], Math.min(visible, half), 0, RAIL_PAD);
  }, []);
  const onTarget = useCallback(
    (visible: number, m: SheetMetrics) => {
      target.current = { visible, half: m.half };
      applyPadding();
    },
    [applyPadding],
  );
  useEffect(applyPadding, [applyPadding, mode, wide]);

  const sheet = SHEETS[mode];
  const browseMode = mode === 'home' || mode === 'search';

  const sheetHeader = browseMode ? (
    <div>
      <SheetSearchBar />
      <div key={mode}>{sheet.header}</div>
    </div>
  ) : (
    <div key={mode}>{sheet.header}</div>
  );

  return (
    <MotionConfig reducedMotion="user">
      <div className="sn-app" data-mode={mode} data-mappick={Boolean(mapPick)}>
        <StationCanvas />
        <MarkersLayer />
        <FloorRail />
        <MapControls ref={rideRef} />
        <BottomSheet
          detent={detent}
          onDetentChange={setDetent}
          topInset={TOP_INSET[mode]}
          contentKey={contentKey}
          label={t('sheetLabel')}
          handleLabel={t('sheetHandle')}
          header={sheetHeader}
          onMove={onMove}
          onTarget={onTarget}
        >
          <div key={mode} className="sn-swap">
            {sheet.body}
          </div>
        </BottomSheet>
        <TopBar />
        <MenuDrawer />
        <DropOverlay />
        <Toaster
          position="top-center"
          offset={{ top: 'calc(env(safe-area-inset-top, 0px) + 66px)' }}
          mobileOffset={{ top: 'calc(env(safe-area-inset-top, 0px) + 66px)' }}
          visibleToasts={2}
          duration={2600}
          toastOptions={{ classNames: { toast: 'sn-toast' } }}
        />
      </div>
    </MotionConfig>
  );
}
