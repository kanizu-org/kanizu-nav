import { MotionConfig } from 'motion/react';
import { useCallback, useEffect, useLayoutEffect, useRef, useState, useSyncExternalStore, type CSSProperties, type ReactNode } from 'react';
import { Toaster } from 'sonner';
import { DropOverlay } from './components/chrome/DropOverlay.tsx';
import { LoadingOverlay } from './components/chrome/LoadingOverlay.tsx';
import { MapErrorOverlay } from './components/chrome/MapErrorOverlay.tsx';
import { MenuDrawer } from './components/chrome/MenuDrawer.tsx';
import { OnboardingModals } from './components/chrome/OnboardingModals.tsx';
import { TopBar } from './components/chrome/TopBar.tsx';
import { Sidebar } from './components/layout/Sidebar.tsx';
import { CutawayPipOverlay } from './components/map/CutawayPipOverlay.tsx';
import { FloorRail } from './components/map/FloorRail.tsx';
import { MapCluster, MapControls } from './components/map/MapControls.tsx';
import { MarkersLayer } from './components/map/MarkersLayer.tsx';
import { StationCanvas } from './components/map/StationCanvas.tsx';
import { CategoryBody, CategoryHeader } from './components/sheets/CategorySheet.tsx';
import { DetailBody, DetailHeader, useSelectedStoreProfile } from './components/sheets/DetailSheet.tsx';
import { HomeBody, HomeHeader } from './components/sheets/HomeSheet.tsx';
import { NavBody, NavHeader } from './components/sheets/NavSheet.tsx';
import { RouteBody, RouteHeader } from './components/sheets/RouteSheet.tsx';
import { SearchBody, SearchHeader } from './components/sheets/SearchSheet.tsx';
import { SheetSearchBar } from './components/sheets/SheetSearchBar.tsx';
import { BottomSheet, type SheetMetrics } from './components/ui/BottomSheet.tsx';
import { Button } from './components/ui/Button.tsx';
import { FixLocationDialog, SnAlertDialog, SnChoiceDialog, SnConfirmDialog } from './components/ui/Dialog.tsx';
import { ToastPill } from './components/ui/ToastPill.tsx';
import { isDevBuild } from './data/aboutContent.ts';
import { DEV_TOOLS } from './state/devTools.ts';
import { storeSections } from './data/placeContent.ts';
import { useT } from './i18n/index.ts';
import { STR } from './i18n/strings.ts';
import { useStationPair, useWorld } from './state/world.ts';
import { useJourney } from './state/journey.ts';
import { JourneyPlanSheet, DoorPin } from './components/sheets/JourneyPlanSheet.tsx';
import { emptyStation } from './wasm/stationAdapter.ts';
import { bundledWorld, isStationLink, type StationHit, type WorldHost } from './wasm/world.ts';
import { CatalogClient } from './knznav/catalog.ts';
import { listDemoBundles, openDemoBundle, openSyntheticStation } from './knznav/open.ts';
import { useWakeLock } from './lib/useWakeLock.ts';
import { knzRuntime } from './wasm/runtime.ts';
import { useActiveRoute, useNavRouteLost } from './state/derived.ts';
import { DEMO_SPEED_MULTIPLIERS, getRustNavState, navState, subscribeRustNavState } from './state/nav.ts';
import { useApp, type SheetMode } from './state/store.ts';

/** One breakpoint: below it the phone layout (bottom sheet), from it up the desktop layout (sidebar). */
const WIDE = '(min-width: 768px)';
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

/** Phone: how much of the top of the map the chrome covers, per mode — the sheet stops below it and the camera keeps subjects under it. */
const TOP_PAD: Record<SheetMode, number> = { home: 64, search: 64, category: 64, detail: 64, route: 118, nav: 106 };
/** …and once a route exists the endpoints fold to one line. */
const TOP_PAD_ROUTE_FOLDED = 72;

/** Right-hand reserve for the floor rail (phone) or the control cluster (desktop). */
const RAIL_PAD = 68;
const CLUSTER_PAD = 84;
const SIDEBAR_W = 392;
/** How far (px) the phone sheet may rise above peek before the cutaway PiP pauses. */
const SHEET_LIFT_SLOP = 8;

const SHEETS: Record<SheetMode, { header: ReactNode; body: ReactNode }> = {
  home: { header: <HomeHeader />, body: <HomeBody /> },
  search: { header: <SearchHeader />, body: <SearchBody /> },
  category: { header: <CategoryHeader />, body: <CategoryBody /> },
  detail: { header: <DetailHeader />, body: <DetailBody /> },
  route: { header: <RouteHeader />, body: <RouteBody /> },
  nav: { header: <NavHeader />, body: <NavBody /> },
};

/** Guard so React `<StrictMode>` double-mount only processes startup discovery & deep links once. */
let handledStartupSearch: string | undefined;

function buildAnchorPayloadFromParams(params: URLSearchParams): string | null {
  const anchorKeys = ['anchor', 'code', 'node', 'unit'] as const;
  let primaryKey: string | null = null;
  let primaryVal: string | null = null;
  for (const key of anchorKeys) {
    const val = params.get(key)?.trim();
    if (val) {
      primaryKey = key;
      primaryVal = val;
      break;
    }
  }
  const to = params.get('to')?.trim() || null;
  const h = params.get('h')?.trim() || null;
  const ns = params.get('ns')?.trim() || null;
  if (!primaryKey) {
    const poi = params.get('poi')?.trim();
    if (poi && (to || h)) {
      primaryKey = 'poi';
      primaryVal = poi;
    }
  }
  if (!primaryKey || !primaryVal) return null;
  const qp = new URLSearchParams();
  qp.set(primaryKey, primaryVal);
  if (primaryKey === 'code' && ns) qp.set('ns', ns);
  if (h) qp.set('h', h);
  if (to) qp.set('to', to);
  return `knznav://anchor?${qp.toString()}`;
}

function applyStartupDeepLinks(params: URLSearchParams): void {
  const profile = params.get('profile')?.trim();
  if (profile === 'fastest' || profile === 'stepfree' || profile === 'indoor') {
    useApp.getState().setProfile(profile);
  }
  const anchorPayload = buildAnchorPayloadFromParams(params);
  if (anchorPayload) {
    const res = useApp.getState().scanAnchor(anchorPayload);
    if (res.ok) return;
  }
  const poiId = params.get('poi');
  if (poiId) useApp.getState().selectPoi(poiId);
}

const worldHost: WorldHost = {
  state(snapshot, flat) { useWorld.setState({ snapshot, flat }); },
  station(station) {
    const s = useApp.getState();
    const overview = emptyStation();
    overview.meta = { ...overview.meta, id: '', name: STR.worldMap, source: 'knznav' };
    s.usePackage(station ?? overview);
    // A background mount or eviction must not dismiss a newer search.
    if (s.mode === 'search' && !s.pick) useApp.setState({ mode: 'search', query: s.query, detent: 'full' });
  },
  place(id) { useApp.getState().selectPoi(id); },
  inside(query) { useApp.getState().submitSearch(query); },
};

// Render the bundled directory on the first paint, before even requesting the
// renderer. Once WASM starts, Rust supplies the view-relative ordering instead.
const demoRequested = typeof location !== 'undefined' && new URLSearchParams(location.search).get('demo') === 'transit';
const transitDemo = (import.meta.env?.DEV || import.meta.env?.MODE === 'demo') && demoRequested;
const worldStart = typeof location !== 'undefined' && !isStationLink(new URLSearchParams(location.search));
const catalogUrl = import.meta.env?.VITE_CATALOG_URL?.trim();
const startAssets = worldStart && (!catalogUrl || demoRequested) ? bundledWorld(transitDemo) : null;

async function startWorld() {
  useWorld.setState({ flat: false });
  try {
    const pins = (import.meta.env?.VITE_CATALOG_PUBLIC_KEYS ?? '').split(',').filter(Boolean);
    const assets = startAssets ?? await new CatalogClient(catalogUrl, pins).refresh();
    await knzRuntime.startWorld(assets, worldHost);
  } catch (error) {
    console.error('[knz-web] world start failed:', error);
    useWorld.setState({ flat: true });
  }
}

function StationDirectory() {
  const { t } = useT();
  const flat = useWorld(s => s.flat);
  if (!startAssets) return flat ? (
    <div role="alert" className="flex items-center gap-2 px-4" data-sheet-ignore>
      {t('loadFailed')}
      <Button size="sm" onClick={startWorld}>{t('worldRetry')}</Button>
    </div>
  ) : <p role="status" className="px-4">{t('loading')}</p>;
  const stations: StationHit[] = JSON.parse(startAssets.index).stations;
  return (
    <section className="px-4">
      <h2 className="sn-sec__title">{t('worldMap')} · {t('worldDemo')}</h2>
      {flat && <p role="status">{t('worldFlat')}</p>}
      <ul>{stations.map(s => <li className="sn-row" key={s.station_id}>{t(s.name)}</li>)}</ul>
    </section>
  );
}

function WorldLabels() {
  const { t } = useT();
  const { snapshot, flat } = useWorld();
  if (!snapshot || flat || snapshot.station_id) return null;
  return (
    <div className="absolute inset-0 pointer-events-none overflow-hidden" aria-hidden="true">
      {knzRuntime.world?.labels().map(label => (
        <span key={label.station_id} className="absolute sn-material rounded-lg px-1.5 whitespace-nowrap text-xs font-bold"
          style={{ left: label.x_pt, top: label.y_pt, transform: 'translate(-50%, -150%)' }}>
          {label.badges.map(badge => (
            <span key={badge.code} className="mr-1" style={{ borderBottom: `3px solid rgb(${badge.color_rgb.join(',')})` }}>
              {label.station_codes.find(code => code.startsWith(badge.code)) ?? badge.code}
            </span>
          ))}
          {t(label.name)}
        </span>
      ))}
    </div>
  );
}

export function App() {
  const { t } = useT();
  const mode = useApp((s) => s.mode);
  const pickingEndpoint = useApp(s => s.pick !== null);
  const walking = mode === 'route' || mode === 'nav' || pickingEndpoint;
  const simulated = useJourney(s => s.simulated);
  const { from, to } = useStationPair();
  const transitEnabled = useJourney(s => s.enabled);
  const journey = transitEnabled && !!from && !!to;
  useEffect(() => {
    if (transitEnabled && from && to && !knzRuntime.world?.transit?.active) {
      void knzRuntime.world?.transit?.plan(from, to, 'step_free');
      setDetent('half');
    }
  }, [transitEnabled, from, to]);
  const overview = useWorld(s => worldStart && !s.snapshot?.station_id) || journey;
  const starting = useWorld(s => worldStart && !s.snapshot);
  const detent = useApp((s) => s.detent);
  const mapPick = useApp((s) => s.mapPick);
  const setDetent = useApp((s) => s.setDetent);
  const contentKey = useApp((s) => `${s.mode}:${s.selectedPoiId ?? ''}:${s.selectedMapPoint?.savedSpotId ?? s.selectedMapPoint?.x ?? ''}:${s.category ?? ''}:${s.routeTo ?? ''}:${s.profile}`);
  const active = useActiveRoute();
  const navRouteLost = useNavRouteLost();
  const rustNav = useSyncExternalStore(subscribeRustNavState, getRustNavState, () => null);
  const arrived = rustNav?.phase.kind === 'arrived';
  // A blocked trip keeps the screen on too: its prompt is what to do now.
  useWakeLock(mode === 'nav' && !navRouteLost && !arrived);
  const wide = useWide();
  const collapsed = useApp((s) => s.sidebarCollapsed);
  const selectedPoiId = useApp((s) => s.selectedPoiId);
  const sceneVersion = useApp((s) => s.sceneVersion);
  const endpointsOpen = useApp((s) => s.endpointsOpen);
  const stylePreset = useApp((s) => s.stylePreset);
  const noPositionDialogOpen = useApp((s) => s.noPositionDialogOpen);
  const zoneDialogOpen = useApp((s) => s.zoneDialogOpen);
  const clearPositionConfirmOpen = useApp((s) => s.clearPositionConfirmOpen);
  const alertDialog = useApp((s) => s.alertDialog);
  const {
    closeNoPositionDialog,
    closeZoneDialog,
    openFixModal,
    confirmFixZone,
    showToast,
    closeClearPositionConfirm,
    clearPosition,
    dismissAlert,
  } = useApp.getState();
  const selectedStore = useSelectedStoreProfile();
  // Only a hero photo floats the grab pill over the sheet; any other store keeps the plain sticky header.
  const isStoreDetail = mode === 'detail' && storeSections(selectedStore).hero;
  const topPad = mode === 'route' && !mapPick && active && !endpointsOpen ? TOP_PAD_ROUTE_FOLDED : TOP_PAD[mode];
  const rideRef = useRef<HTMLDivElement>(null);

  useLayoutEffect(() => {
    document.documentElement.dataset.style = stylePreset;
  }, [stylePreset]);

  // The route owns its session even while the user is looking at the world.
  useLayoutEffect(() => {
    knzRuntime.world?.setWalking(walking);
  }, [walking]);

  // Guidance can never outlive its route: fall back to the planner, which explains why — it never quietly
  // swaps in a different kind of route. A blocked trip keeps its prompt, Try again and End.
  useEffect(() => {
    if (navRouteLost) useApp.setState({ mode: 'route', detent: 'half', playing: false, stepIndex: 0 });
  }, [navRouteLost]);

  // Only a direct station link needs the legacy bundle discovery path.
  useEffect(() => {
    const search = location.search;
    if (handledStartupSearch === search) return;
    handledStartupSearch = search;
    const params = new URLSearchParams(search);
    const bundle = params.get('bundle');
    if (worldStart) {
      worldHost.station(null);
      applyStartupDeepLinks(params);
      void startWorld();
      return;
    }

    if (bundle === 'synthetic') {
      void listDemoBundles().then((bundles) => useApp.getState().setDemoBundles(bundles));
      void openSyntheticStation({ silent: true }).then(() => {
        applyStartupDeepLinks(params);
      });
      return;
    }

    if (bundle) {
      void listDemoBundles().then((bundles) => useApp.getState().setDemoBundles(bundles));
      void openDemoBundle(bundle).then((ok) => {
        if (ok) applyStartupDeepLinks(params);
        if (!ok) {
          void openSyntheticStation({ silent: true }).then(() => {
            applyStartupDeepLinks(params);
          });
        }
      });
      return;
    }

    void listDemoBundles().then((bundles) => {
      const s = useApp.getState();
      s.setDemoBundles(bundles);
      if (bundles.length > 0 && !s.loadingPackage && s.mode === 'home' && !s.query) {
        void openDemoBundle(bundles[0].slug, { silent: true }).then((ok) => {
          if (ok) applyStartupDeepLinks(params);
          if (!ok) {
            void openSyntheticStation({ silent: true }).then(() => {
              applyStartupDeepLinks(params);
            });
          }
        });
      } else {
        void openSyntheticStation({ silent: true }).then(() => {
          applyStartupDeepLinks(params);
        });
      }
    });
  }, []);

  useEffect(() => {
    const isEditable = (target: EventTarget | null) => {
      if (!(target instanceof HTMLElement)) return false;
      const tag = target.tagName;
      return tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT' || target.isContentEditable;
    };
    const onKey = (e: KeyboardEvent) => {
      const s = useApp.getState();
      if (e.key === 'Escape') {
        // An open dialog handles its own Escape; it must not also pop the sheet underneath.
        if (
          e.defaultPrevented ||
          s.menuOpen ||
          !s.termsAccepted ||
          s.tutorialOpen ||
          s.fixModalOpen ||
          s.noPositionDialogOpen ||
          s.zoneDialogOpen ||
          s.clearPositionConfirmOpen ||
          s.alertDialog ||
          isEditable(e.target)
        ) {
          return;
        }
        if (s.opsOpen) return s.setOpsOpen(false);
        if (s.mode === 'home' && !s.mapPick) return;
        s.back();
        return;
      }
      if (!DEV_TOOLS || !s.termsAccepted || s.tutorialOpen) return;
      if (e.metaKey || e.ctrlKey || e.altKey || isEditable(e.target)) return;
      if (e.defaultPrevented || e.repeat) return;
      if (e.key === ' ' && s.mode === 'nav') {
        const el = e.target instanceof HTMLElement ? e.target : null;
        if (
          el?.closest(
            'button, a, summary, [role="button"], [role="switch"], [role="radio"], [role="slider"], [role="tab"], [role="menuitem"]',
          )
        ) {
          return;
        }
        e.preventDefault();
        if (!s.playing && navState.total > 0 && navState.progress >= navState.total - 0.05) return;
        s.setPlaying(!s.playing);
      } else if (e.key === '[' || e.key === ']') {
        const idx = DEMO_SPEED_MULTIPLIERS.indexOf(s.demoSpeed);
        if (idx < 0) return;
        const nextIdx = e.key === '[' ? Math.max(0, idx - 1) : Math.min(DEMO_SPEED_MULTIPLIERS.length - 1, idx + 1);
        if (nextIdx !== idx) s.setDemoSpeed(DEMO_SPEED_MULTIPLIERS[nextIdx]);
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);

  // Linked motion: the floating controls ride the sheet from the same per-frame value —
  // they never run a transition of their own that could drift out of step.
  // The phone PiP lives in the ride stack and is only live while the sheet rests at peek:
  // it pauses (GPU Pass 2 off) as soon as the sheet heads for, or lifts toward, half or full.
  const [sheetLifted, setSheetLifted] = useState(false);
  const lift = useRef({ target: false, visible: false });
  const syncLifted = useCallback(() => {
    const lifted = lift.current.target || lift.current.visible;
    setSheetLifted((prev) => (prev === lifted ? prev : lifted));
  }, []);
  const onMove = useCallback((visible: number, m: SheetMetrics) => {
    const up = visible > m.peek + SHEET_LIFT_SLOP;
    if (up !== lift.current.visible) {
      lift.current.visible = up;
      syncLifted();
    }
    const el = rideRef.current;
    if (!el) return;
    const fullOpen = m.half >= m.full - 1;
    const over = fullOpen
      ? Math.min(1, Math.max(0, (visible - (m.full - 64)) / 64))
      : Math.min(1, Math.max(0, (visible - m.half) / 64));
    el.style.transform = `translate3d(0, ${-Math.min(visible, m.half + 64).toFixed(1)}px, 0)`;
    el.style.opacity = (1 - over).toFixed(3);
    el.style.visibility = over >= 1 ? 'hidden' : 'visible';
  }, [syncLifted]);

  // The camera keeps its subject clear of whatever covers the map. On desktop that is the
  // sidebar: collapsing it glides the left padding to zero, so the station re-centres.
  const target = useRef({ visible: 180, half: 340 });
  const applyPadding = useCallback(() => {
    const { visible, half } = target.current;
    if (wide) knzRuntime.setPadding(16, 16, collapsed ? 0 : SIDEBAR_W, CLUSTER_PAD);
    else knzRuntime.setPadding(topPad, Math.min(visible, half), 0, RAIL_PAD);
  }, [wide, collapsed, topPad]);
  const onTarget = useCallback(
    (visible: number, m: SheetMetrics) => {
      target.current = { visible, half: m.half };
      lift.current.target = visible > m.peek + SHEET_LIFT_SLOP;
      syncLifted();
      applyPadding();
    },
    [applyPadding, syncLifted],
  );
  const onSettle = useCallback(() => {
    window.dispatchEvent(new Event('sn:sheet-settle'));
  }, []);
  useEffect(applyPadding, [applyPadding]);

  // Anything that puts new content in the panel opens it again.
  useEffect(() => {
    if (useApp.getState().sidebarCollapsed) useApp.getState().setSidebarCollapsed(false);
  }, [mode, selectedPoiId, mapPick]);

  const browseMode = !journey && (mode === 'home' || mode === 'search');
  const sheet = journey ? { header: null, body: <JourneyPlanSheet /> }
    : starting && browseMode ? (startAssets ? { header: null, body: <StationDirectory /> } : { header: <StationDirectory />, body: null })
    : SHEETS[mode];


  return (
    <MotionConfig reducedMotion="user">
      <div className="sn-app" data-mode={mode} data-mappick={Boolean(mapPick)} data-layout={wide ? 'wide' : 'narrow'} style={{ '--sn-top-pad': `${topPad}px` } as CSSProperties}>
        <StationCanvas />
        <WorldLabels />
        {simulated && <span data-testid="simulated" className="pointer-events-none absolute top-16 right-3 z-20 rounded-full bg-amber-200 text-black font-semibold px-3 py-1 text-xs">{t('worldDemo')}</span>}
        <MarkersLayer bitmapLabels={!transitDemo} journey={journey} />
        {journey && <DoorPin />}
        {wide && <CutawayPipOverlay wide sidebarCollapsed={collapsed} />}
        {wide ? (
          <>
            <Sidebar header={sheet.header} body={sheet.body} contentKey={contentKey} />
            {(!overview || walking) && <MapCluster />}
          </>
        ) : (
          <>
            {!overview && <FloorRail />}
            {(!overview || walking) && <MapControls ref={rideRef} top={<CutawayPipOverlay wide={false} sidebarCollapsed={collapsed} paused={sheetLifted} />} />}
            <BottomSheet
              key={sceneVersion > 0 ? 'ready' : 'init'}
              detent={detent}
              onDetentChange={setDetent}
              topInset={topPad}
              overlayGrab={isStoreDetail}
              contentKey={contentKey}
              label={t('sheetLabel')}
              handleLabel={t('sheetHandle')}
              detentLabels={{ peek: t('detentPeek'), half: t('detentHalf'), full: t('detentFull') }}
              header={
                isStoreDetail ? null : (
                  <div>
                    {browseMode && <SheetSearchBar />}
                    <div key={mode}>{sheet.header}</div>
                  </div>
                )
              }
              onMove={onMove}
              onTarget={onTarget}
              onSettle={onSettle}
            >
              <div key={mode} className="sn-swap">
                {isStoreDetail && sheet.header}
                {sheet.body}
              </div>
            </BottomSheet>
            <TopBar />
          </>
        )}
        <MenuDrawer />
        <OnboardingModals />
        <FixLocationDialog />
        <SnChoiceDialog
          open={noPositionDialogOpen}
          title={t('noPosition')}
          body={t('noPositionBody')}
          testId="no-position-dialog"
          onCancel={closeNoPositionDialog}
          choices={[
            {
              id: 'no-position-pick',
              label: t('pickWhereIAm'),
              variant: 'primary',
              onSelect: () => {
                closeNoPositionDialog();
                openFixModal();
              },
            },
          ]}
        />
        <SnChoiceDialog
          open={zoneDialogOpen}
          title={t('zoneAmbiguousPrompt')}
          body={t('zoneAmbiguousBody')}
          testId="zone-disambiguation-dialog"
          onCancel={closeZoneDialog}
          choices={[
            {
              id: 'zone-choice-inside',
              label: t('paidZone'),
              variant: 'primary',
              onSelect: () => {
                confirmFixZone(true);
                showToast(t('zoneConfirmedToast'));
              },
            },
            {
              id: 'zone-choice-outside',
              label: t('freeZone'),
              variant: 'tinted',
              onSelect: () => {
                confirmFixZone(false);
                showToast(t('zoneConfirmedToast'));
              },
            },
          ]}
        />
        <SnConfirmDialog
          open={clearPositionConfirmOpen}
          title={t('clearPosition')}
          body={t('clearPositionConfirm')}
          confirmLabel={t('clearPosition')}
          destructive
          testId="clear-position-confirm"
          onCancel={closeClearPositionConfirm}
          onConfirm={clearPosition}
        />
        <SnAlertDialog
          open={alertDialog !== null}
          title={alertDialog?.title ?? ''}
          body={alertDialog?.body}
          testId="app-alert-dialog"
          onClose={dismissAlert}
        />
        <ToastPill />
        <LoadingOverlay />
        <MapErrorOverlay />
        {isDevBuild() && <DropOverlay />}
        <Toaster
          position="top-center"
          offset={{ top: 'calc(env(safe-area-inset-top, 0px) + 16px)' }}
          mobileOffset={{ top: 'calc(env(safe-area-inset-top, 0px) + 66px)' }}
          visibleToasts={2}
          duration={2600}
          toastOptions={{ classNames: { toast: 'sn-toast', actionButton: 'sn-toast__action' } }}
        />
      </div>
    </MotionConfig>
  );
}
