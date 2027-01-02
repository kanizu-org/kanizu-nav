import { useT } from '../i18n/index.ts';
import { chunk, lazyPart } from '../lib/lazyPart.tsx';
import { useApp } from '../state/store.ts';

/**
 * Everything the first paint does not show. The home and search sheets stay in the entry: search takes the
 * keyboard the moment the field is tapped, and its Enter and arrow keys act on rows that must already exist.
 */
export const mapChrome = chunk(() => import('./map/MapChrome.tsx'));
export const cutaway = chunk(() => import('./map/CutawayPipOverlay.tsx'));
export const categorySheet = chunk(() => import('./sheets/CategorySheet.tsx'));
export const detailSheet = chunk(() => import('./sheets/DetailSheet.tsx'));
export const routeSheet = chunk(() => import('./sheets/RouteSheet.tsx'));
export const navSheet = chunk(() => import('./sheets/NavSheet.tsx'));
export const journeySheet = chunk(() => import('./sheets/JourneyPlanSheet.tsx'));
export const menuDrawer = chunk(() => import('./chrome/MenuDrawer.tsx'));
export const appDialogs = chunk(() => import('./chrome/AppDialogs.tsx'));
export const onboarding = chunk(() => import('./chrome/OnboardingModals.tsx'));
export const devPanels = chunk(() => import('./chrome/DevPanels.tsx'));

/** Idle prefetch, likeliest next tap first. `devPanels` stays out: only `?dev=1` ever opens it. */
export const IDLE_CHUNKS = [mapChrome, categorySheet, detailSheet, routeSheet, menuDrawer, appDialogs, navSheet, cutaway, onboarding, journeySheet];

/** Holds the peek height a header gives the phone sheet, so the sheet does not drop and rise again. */
const headerGap = <div className="h-20" aria-hidden="true" />;

function Loading() {
  const { t } = useT();
  return (
    <p role="status" className="sn-sub m-0 px-4">
      {t('loading')}
    </p>
  );
}
const body = { fallback: <Loading /> };
const header = { fallback: headerGap };

export const FloorRail = lazyPart(mapChrome, (m) => m.PhoneFloorRail);
export const MapCluster = lazyPart(mapChrome, (m) => m.DesktopMapCluster);
export const MapControls = lazyPart(mapChrome, (m) => m.PhoneMapControls);
export const CutawayPipOverlay = lazyPart(cutaway, (m) => m.CutawayPipOverlay, { useWanted: () => useApp((s) => s.mode === 'nav') });

export const CategoryHeader = lazyPart(categorySheet, (m) => m.CategoryHeader, header);
export const CategoryBody = lazyPart(categorySheet, (m) => m.CategoryBody, body);
export const DetailHeader = lazyPart(detailSheet, (m) => m.DetailHeader, header);
export const DetailBody = lazyPart(detailSheet, (m) => m.DetailBody, body);
export const RouteHeader = lazyPart(routeSheet, (m) => m.RouteHeader, header);
export const RouteBody = lazyPart(routeSheet, (m) => m.RouteBody, body);
export const NavHeader = lazyPart(navSheet, (m) => m.NavHeader, header);
export const NavBody = lazyPart(navSheet, (m) => m.NavBody, body);
export const JourneyPlanSheet = lazyPart(journeySheet, (m) => m.JourneyPlanSheet, body);
export const DoorPin = lazyPart(journeySheet, (m) => m.DoorPin);

export const MenuDrawer = lazyPart(menuDrawer, (m) => m.MenuDrawer, { useWanted: () => useApp((s) => s.menuOpen) });
export const AppDialogs = lazyPart(appDialogs, (m) => m.AppDialogs, {
  useWanted: () => useApp((s) => s.fixModalOpen || s.noPositionDialogOpen || s.zoneDialogOpen || s.clearPositionConfirmOpen || s.alertDialog !== null),
});
/** The scrim is up from the first frame, so nothing behind it can be tapped before the terms are agreed to. */
export const OnboardingModals = lazyPart(onboarding, (m) => m.OnboardingModals, {
  fallback: <div className="sn-modal-backdrop" />,
  useWanted: () => useApp((s) => !s.termsAccepted || s.tutorialOpen),
});
export const DevPanels = lazyPart(devPanels, (m) => m.DevPanels);
