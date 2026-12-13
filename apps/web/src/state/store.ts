import { create } from 'zustand';
import { defaultLockerTelemetryProvider, hydrateStationLockers } from '../data/lockerTelemetry.ts';
import { heroPhotos } from '../data/heroPhotoCache.ts';
import { recordToStoreProfile, type ContentBadge, type ContentSummary } from '../data/placeContent.ts';
import { fetchStoreSidecar, resolveHeroImageUrl, SYNTHETIC_STORE_PROFILES, type StoreProfile } from '../data/storePages.ts';
import { parseLang, uiLocale } from '../i18n/lang.ts';
import type { CategoryId, Lang, Locale, LockerSize, NodeCoord, PoiId, RouteProfile, Station } from '../domain/types.ts';
import type { DemoBundleEntry } from '../knznav/open.ts';
import { knzRuntime } from '../wasm/runtime.ts';
import { emptyStation } from '../wasm/stationAdapter.ts';
import type { QuickPickItem, RustGuidedRoute, RustNavResponse, RustNavState, RustPositionEstimate, RustRouteFloor, RustRouteSyncReply, ViewMode } from '../wasm/types.ts';
import type { ActiveRoute } from './derived.ts';
import { DEFAULT_EXPLODE, type CutawayMode } from './floorRail.ts';
import { cancelSpeech, resolveVoiceMode, type VoicePreference } from './cueDispatcher.ts';
import { cancelPendingOffRoute, clearCueAnnouncement, emitNavProgress, getRustNavState, initVoicePref, navState, nextNavNowMs, pointAt, resetCueDispatcher, setRustNavState, type DemoWalkSpeed } from './nav.ts';
import { OnboardingController } from './onboarding.ts';
import { routeSyncStep } from './routeSync.ts';
import {
  MySpotStore,
  resolveMySpot,
  sanitizeSpotName,
  type MySpot,
  type SaveSpotResult,
} from './mySpots.ts';
import { pickL10n } from '../i18n/lang.ts';
import { formatStr, STR } from '../i18n/strings.ts';

export const ARRIVAL_EXIT_SPAN_M = 64;
export const ARRIVAL_EXIT_DURATION_MS = 800;
export const ROUTE_ENDED_UNDO_DURATION_MS = 5000;

export type SheetMode = 'home' | 'search' | 'category' | 'detail' | 'route' | 'nav';
export type Detent = 'peek' | 'half' | 'full';
export type CategoryKey = CategoryId | 'saved' | (string & {});
export type SortKey = 'near' | 'name' | 'vacancy';
export type StylePreset = 'evolved' | 'reference';

export interface Filters {
  thisFloor: boolean;
  zone: 'paid' | 'unpaid' | null;
  open: boolean;
  vacant: boolean;
  accessible: boolean;
  /** A sidecar service badge results must carry. */
  badge: ContentBadge | null;
}

const NO_FILTERS: Filters = { thisFloor: false, zone: null, open: false, vacant: false, accessible: false, badge: null };

const persisted = <T,>(key: string, fallback: T): T => {
  try {
    const raw = localStorage.getItem(`stanavi:${key}`);
    return raw ? (JSON.parse(raw) as T) : fallback;
  } catch {
    return fallback;
  }
};
const persist = (key: string, value: unknown) => {
  try {
    localStorage.setItem(`stanavi:${key}`, JSON.stringify(value));
  } catch {
    /* private mode: preferences simply do not persist */
  }
};

const urlParams = typeof location !== 'undefined' ? new URLSearchParams(location.search) : null;
const urlLang = urlParams?.get('lang') ?? null;
const urlStyle = urlParams?.get('style') ?? null;
const initialLang: Lang = urlLang ? parseLang(urlLang) : parseLang(persisted<string>('lang', persisted<string>('locale', 'ja')));
const onboardingController = new OnboardingController();
const initialOnboarding = onboardingController.getSnapshot();
const mySpotStore = new MySpotStore();

const initialStylePreset = (): StylePreset => {
  if (urlStyle === 'reference' || urlStyle === 'evolved') return urlStyle;
  const saved = persisted<string>('stylePreset', 'evolved');
  return saved === 'reference' ? 'reference' : 'evolved';
};

export interface MapPin {
  nodeId?: number;
  levelId: string;
  x: number;
  y: number;
  z: number;
  /** Optional saved spot name or custom label carried into route endpoints and detail sheets. */
  name?: string;
  /** Optional saved spot id when this map point corresponds to a saved My Spot. */
  savedSpotId?: string;
}

export type RouteEndpoint = 'here' | 'map' | PoiId;

export interface NavEndpointsSnapshot {
  routeFrom: RouteEndpoint;
  routeTo: RouteEndpoint | null;
  fromMapPin: MapPin | null;
  toMapPin: MapPin | null;
}

export interface ToastAction {
  label: string;
  onAction: () => void;
}

export interface ToastMessage {
  id: number;
  text: string;
  action?: ToastAction;
  durationMs?: number;
}

export interface EndedNavSnapshot {
  routeFrom: RouteEndpoint;
  routeTo: RouteEndpoint | null;
  fromMapPin: MapPin | null;
  toMapPin: MapPin | null;
  preNavEndpoints: NavEndpointsSnapshot | null;
  activeNavRoute: ActiveRoute | null;
  profile: RouteProfile;
  stepIndex: number;
  playing: boolean;
  follow: boolean;
  manualPeek: boolean;
  headingUp: boolean;
  navOverview: boolean;
  navOptionsOpen: boolean;
  activeLevel: string;
  viewMode: ViewMode;
  preRouteViewMode: ViewMode | null;
  routeViewModeOverridden: boolean;
  hereNodeId: number;
  progressM: number;
}

export interface RerouteNote {
  blockedId: string;
  prevElevators?: string[];
}

export interface AppState {
  /** Chrome language, derived from `lang`. */
  locale: Locale;
  /** BCP-47 UI language: names, Rust calls and `<html lang>`. */
  lang: Lang;
  stylePreset: StylePreset;
  station: Station;
  storeProfiles: StoreProfile[];
  /** A sideloaded place-content `.zip` is joined to the open station. */
  placeContentLoaded: boolean;
  /** Bumped whenever the station or its sidecar changes: hero photos re-resolve. */
  contentVersion: number;
  sceneVersion: number;
  loadingPackage: boolean;
  /** Dev/preview local `.knznav` bundles discovered dynamically at runtime (empty in production). */
  demoBundles: DemoBundleEntry[];
  /** Currently loaded dev bundle slug, or null when on the synthetic station or a dropped file. */
  activeBundleSlug: string | null;

  viewMode: ViewMode;
  /** Prior 2D/3D preference saved upon entering Route Preview so exiting restores it cleanly. */
  preRouteViewMode: ViewMode | null;
  /** True once the user manually toggles 2D/3D while in Route Preview or Nav. */
  routeViewModeOverridden: boolean;
  /** The floor spread asked for in "All floors"; the map clamps what it draws (`explodeMax`). */
  explode: number;
  /** 3D shows the active storey alone (the default) or every storey below it too. */
  cutawayMode: CutawayMode;
  activeLevel: string;
  bearing: number;

  mode: SheetMode;
  /** Where "back" returns to from detail / route. */
  returnMode: SheetMode;
  detent: Detent;
  query: string;
  /** Submitted keyword query currently shown in result-set (`category`) mode, or null. */
  resultQuery: string | null;
  category: CategoryKey | null;
  filters: Filters;
  sort: SortKey;
  selectedPoiId: PoiId | null;
  /** Non-null when viewing a dropped map point or coordinate-fallback saved spot in detail mode. */
  selectedMapPoint: MapPin | null;
  /** Non-null while search is choosing a route endpoint. */
  pick: 'from' | 'to' | null;
  /** Non-null while the user is tapping the map to pick a route endpoint or teleport starting point. */
  mapPick: 'from' | 'to' | 'teleport' | null;
  fromMapPin: MapPin | null;
  toMapPin: MapPin | null;

  routeFrom: RouteEndpoint;
  routeTo: RouteEndpoint | null;
  /** Route endpoints captured on `startNav()` so `endNav()` restores the planned route after mid-nav reroutes. */
  preNavEndpoints: NavEndpointsSnapshot | null;
  /**
   * The trip's route once the core replaced it mid-trip (a replanned start, `nav.set_options`, a reroute, a floor
   * confirmation, an outage), or `'withdrawn'` while the core has withdrawn it (a blocked trip, ADR-05): no steps,
   * ribbon or walk until a route replaces the block. Null follows the planned preview.
   */
  activeNavRoute: ActiveRoute | 'withdrawn' | null;
  /** Monotonic session counter incremented only when a fresh `nav.start` is required (not on mid-trip `nav.*` replans). */
  navSessionId: number;
  profile: RouteProfile;
  /** Explicit, user-requested view of a non-step-free alternative. */
  allowStairsPreview: boolean;
  stepIndex: number;
  playing: boolean;
  /** Automatically begin Demo Walk when tapping Start (default true in demo/dev mode). */
  autoDemoWalk: boolean;
  /** Opt-in debug toggle: show demo playback scrubber & step controls inside the nav sheet (OFF by default). */
  showDemoControls: boolean;
  demoSpeed: DemoWalkSpeed;
  /** Snapshot captured when `endNav()` ends an active trip so the 5 s Undo toast can restore it cleanly. */
  endedNavSnapshot: EndedNavSnapshot | null;
  follow: boolean;
  /** True while the user manually inspects another floor during active nav (`ManualPeek`). */
  manualPeek: boolean;
  /** Route preview floor legs from `map.route_floors`, for vertical-junction transition bubbles. */
  previewFloors: RustRouteFloor[];
  /** Currently inspected route leg index in preview (or null when unpinned). */
  previewLeg: number | null;
  /** In 3D active navigation, orient camera azimuth behind walking direction when following. */
  headingUp: boolean;
  /** In active navigation, temporarily pull back to show the full route overview (North-Up). */
  navOverview: boolean;
  hereNodeId: number;
  /** Baseline starting point (station default or user-teleported node) restored when ending nav or clearing a route. */
  baseHereNodeId: number;
  /**
   * False when the device has no position fix (deep underground, permission denied).
   * Nothing may then claim a walking time "from here", and a route needs an explicit origin.
   */
  positionAvailable: boolean;

  blocked: string[];
  /** Set when an outage changed the route under the user. */
  rerouteNote: RerouteNote | null;
  /** Device-local saved places (`kanizu_my_spots_v1`) across all stations. */
  mySpots: MySpot[];
  recent: PoiId[];
  reservations: Record<PoiId, LockerSize>;
  menuOpen: boolean;
  opsOpen: boolean;
  /** Desktop only: the sidebar is slid away and the map has the whole window. */
  sidebarCollapsed: boolean;
  /** Phone only: the route endpoint editor is unfolded over the one-line summary. */
  endpointsOpen: boolean;
  /** Active nav: mid-trip options card open inside the nav sheet. */
  navOptionsOpen: boolean;
  /** Active nav: Fix Location modal open with effort-ordered quick picks & zone confirmation. */
  fixModalOpen: boolean;
  quickPicks: QuickPickItem[];
  suggestedLevelId: string | null;
  zoneAmbiguous: boolean;
  positionAccuracyM: number;
  positionTier: RustPositionEstimate['tier'] | null;
  floorLocked: boolean;
  floorConfidence: number;
  /** Bumps every time Rust emits `estimate.relocated === true` so the map puck fades in cleanly. */
  relocatedSeq: number;
  /** Action-choice dialog when Locate is tapped with no position fix. */
  noPositionDialogOpen: boolean;
  /** Action-choice dialog for Inside / Outside fare-gate disambiguation. */
  zoneDialogOpen: boolean;
  /** Confirmation dialog before deliberately dropping the position fix ("Clear location"). */
  clearPositionConfirmOpen: boolean;
  /** Informational alert (e.g. a package that failed to open); null when nothing to report. */
  alertDialog: { title: string; body: string } | null;
  /** Floating bottom toast pill (auto-dismissing, aria-live="polite"). */
  toastMessage: ToastMessage | null;
  voicePref: VoicePreference;
  termsAccepted: boolean;
  tutorialSeen: boolean;
  tutorialOpen: boolean;

  setLocale(l: Locale): void;
  setLang(l: Lang): void;
  setStylePreset(s: StylePreset): void;
  setViewMode(m: ViewMode): void;
  setExplode(k: number): void;
  setCutawayMode(mode: CutawayMode): void;
  setActiveLevel(id: string): void;
  setBearing(b: number): void;
  setDetent(d: Detent): void;
  setMenuOpen(o: boolean): void;
  setOpsOpen(o: boolean): void;
  setSidebarCollapsed(c: boolean): void;
  setEndpointsOpen(o: boolean): void;
  setNavOptionsOpen(o: boolean): void;
  openFixModal(): void;
  closeFixModal(): void;
  openNoPositionDialog(): void;
  closeNoPositionDialog(): void;
  openZoneDialog(): void;
  closeZoneDialog(): void;
  openClearPositionConfirm(): void;
  closeClearPositionConfirm(): void;
  /** Confirmed "Clear location": drop the fix so nothing claims a walking time from here. */
  clearPosition(): void;
  showAlert(title: string, body: string): void;
  dismissAlert(): void;
  showToast(text: string, opts?: { action?: ToastAction; durationMs?: number }): void;
  clearToast(id: number): void;
  applyPositionEstimate(est: RustPositionEstimate | null): void;
  confirmFloor(levelId: string): void;
  applyFixQuickPick(item: QuickPickItem): void;
  scanAnchor(payload: string, opts?: { asCode?: boolean }): { ok: boolean; to?: string; levelId?: string };
  confirmFixZone(paid: boolean): void;
  setVoicePref(v: VoicePreference): void;
  acceptTerms(): void;
  completeTutorial(): void;
  openTutorial(): void;
  setPositionAvailable(v: boolean): void;

  goHome(): void;
  openSearch(pick?: 'from' | 'to' | null): void;
  startMapPick(target: 'from' | 'to' | 'teleport'): void;
  cancelMapPick(): void;
  resolveMapPoint(pin: MapPin): void;
  teleportHere(nodeId: number, coord?: NodeCoord): void;
  resetHere(): void;
  setQuery(q: string): void;
  submitSearch(q?: string): void;
  openCategory(c: CategoryKey): void;
  setFilter<K extends keyof Filters>(k: K, v: Filters[K]): void;
  resetFilters(): void;
  setSort(s: SortKey): void;
  selectPoi(id: PoiId, opts?: { keepLevel?: boolean }): void;
  selectMapPoint(pin: MapPin): void;
  openSavedSpot(spotId: string): boolean;
  routeToSavedSpot(spotId: string, profile?: RouteProfile): void;
  startFromSavedSpot(spotId: string): void;
  pickSavedSpotEndpoint(spotId: string): boolean;
  back(): void;

  planRoute(to: RouteEndpoint, from?: RouteEndpoint): void;
  clearRoute(): void;
  setProfile(p: RouteProfile): void;
  swapEndpoints(): void;
  setAllowStairsPreview(v: boolean): void;
  startNav(): void;
  endNav(): void;
  undoEndNav(): void;
  finishArrivalNav(opts?: { openDetails?: boolean }): void;
  setStep(i: number): void;
  setPlaying(p: boolean): void;
  setAutoDemoWalk(v: boolean): void;
  setShowDemoControls(v: boolean): void;
  setDemoSpeed(speed: DemoWalkSpeed): void;
  setFollow(f: boolean): void;
  peekFloor(levelId: string): void;
  setPreviewFloors(floors: RustRouteFloor[]): void;
  setPreviewLeg(leg: number | null): void;
  setHeadingUp(h: boolean): void;
  setNavOverview(v: boolean): void;
  stepNav(delta: 1 | -1): void;
  confirmNavFloor(levelId: string): void;
  acceptNavReroute(): void;
  declineNavReroute(): void;
  confirmNavArrival(): void;
  setMidTripProfile(p: RouteProfile): 'route' | 'step_free_blocked_by_outage' | 'no_route' | null;
  rerouteAround(connectorId: string, fromNodeId: number, prevElevators?: string[]): void;
  rerouteFromNode(fromNodeId: number, coord?: NodeCoord): void;

  toggleBlocked(id: string, prevElevators?: string[]): void;
  resetDemo(): void;
  toggleSavePoi(id: PoiId): SaveSpotResult;
  toggleSavePoint(pin: MapPin): SaveSpotResult;
  renameMySpot(spotId: string, name: string): MySpot | null;
  removeMySpot(spotId: string): { spot: MySpot; index: number } | null;
  restoreMySpot(spot: MySpot, index: number): boolean;
  setReservation(poiId: PoiId, size: LockerSize | null): void;

  setLoadingPackage(v: boolean): void;
  setDemoBundles(bundles: DemoBundleEntry[]): void;
  setStoreProfiles(profiles: StoreProfile[]): void;
  /** Joins a sidecar `.zip` to the open station; returns the core's summary. Throws on a broken archive. */
  loadPlaceContent(bytes: Uint8Array): ContentSummary;
  clearPlaceContent(): void;
  usePackage(station: Station, bundleSlug?: string | null): void;
}

function enterRouteView(s: AppState): Pick<AppState, 'viewMode' | 'preRouteViewMode' | 'routeViewModeOverridden'> {
  const alreadyRouting = s.preRouteViewMode !== null;
  const preRouteViewMode = alreadyRouting ? s.preRouteViewMode : s.viewMode;
  const routeViewModeOverridden = alreadyRouting ? s.routeViewModeOverridden : false;
  const viewMode = routeViewModeOverridden ? s.viewMode : '3d';
  return { viewMode, preRouteViewMode, routeViewModeOverridden };
}

function exitRouteView(s: AppState): Pick<AppState, 'viewMode' | 'preRouteViewMode' | 'routeViewModeOverridden'> {
  const viewMode = s.preRouteViewMode != null && !s.routeViewModeOverridden ? s.preRouteViewMode : s.viewMode;
  return { viewMode, preRouteViewMode: null, routeViewModeOverridden: false };
}

/**
 * Applies a mid-trip Rust `nav.*` replan response (`nav.set_options`, `nav.reroute.accept`,
 * `nav.confirm_floor`). The route sync has already adopted any route it replaced (`syncNavRoute`);
 * this applies the caller's own changes on top.
 */
function applyNavReplan(
  set: (partial: Partial<AppState>) => void,
  get: () => AppState,
  res: RustNavResponse | null,
  opts?: { profile?: RouteProfile; activeLevel?: string; clearRerouteNote?: boolean },
): void {
  if (!res) return;
  if (res.nav) setRustNavState(res.nav);
  const s = get();
  const patch: Partial<AppState> = {};
  if (opts?.profile) {
    patch.profile = opts.profile;
    navTripProfile = opts.profile;
    if (res.guidance && typeof s.activeNavRoute === 'object' && s.activeNavRoute) {
      patch.activeNavRoute = { ...s.activeNavRoute, profile: opts.profile, tone: opts.profile === 'stepfree' ? 'stepfree' : 'route' };
    }
  }
  if (opts?.activeLevel) patch.activeLevel = opts.activeLevel;
  if (opts?.clearRerouteNote) {
    patch.rerouteNote = null;
    patch.allowStairsPreview = false;
  }
  if (res.nav) patch.stepIndex = res.nav.step_index;
  if (Object.keys(patch).length > 0) set(patch);
}

/* ─────────────── route sync: the trip shows the route the core follows ─────────────── */

/** The core's `route_revision` of the route the trip shows; null until `nav.start` names one. */
let shownRouteRevision: number | null = null;
/** The profile the trip started under, for the tone of a route the core replaces. */
let navTripProfile: RouteProfile | null = null;

/** Runs for every `nav.*`, `position.*`, `asset.*` and `overlay.*` reply that names a `route_revision`. */
function syncNavRoute(method: string, reply: RustRouteSyncReply): void {
  if (method === 'nav.start') shownRouteRevision = null;
  let step = routeSyncStep(shownRouteRevision, reply);
  if (step.kind === 'catch_up') {
    const caught = knzRuntime.navGuidance();
    // A failed read leaves what is shown; the next reply tries again.
    if (!caught) return;
    const revision = caught.route_revision ?? step.revision;
    step = caught.guidance ? { kind: 'adopt', revision, guidance: caught.guidance } : { kind: 'withdraw', revision };
  }
  switch (step.kind) {
    case 'none':
      return;
    case 'record':
      shownRouteRevision = step.revision;
      return;
    case 'adopt':
      if (adoptNavGuidance(step.guidance, reply.nav ?? null)) shownRouteRevision = step.revision;
      return;
    case 'withdraw':
      withdrawNavGuidance(reply.nav ?? null);
      shownRouteRevision = step.revision;
      return;
  }
}
knzRuntime.setRouteSyncListener(syncNavRoute);

/** Puts the trip on `guidance`, with the dot where `nav` measured it along the new route. */
function adoptNavGuidance(guidance: RustGuidedRoute, nav: RustNavState | null): boolean {
  const adapted = knzRuntime.adaptGuidance(guidance);
  if (!adapted) return false;
  const s = useApp.getState();
  const profile = navTripProfile ?? s.profile;
  const total = adapted.cumulative[adapted.cumulative.length - 1] ?? 0;
  const progress = Math.min(total, Math.max(0, nav?.progress_m ?? 0));
  navState.route = adapted;
  navState.total = total;
  navState.progress = progress;
  navState.easeTarget = null;
  navState.hasHeading = false;
  pointAt(adapted, progress, navState);
  navState.placed = true;
  useApp.setState({
    activeNavRoute: { route: adapted, profile, stairsPreview: false, tone: profile === 'stepfree' ? 'stepfree' : 'route' },
    ...(nav ? { stepIndex: nav.step_index } : {}),
  });
  if (nav) setRustNavState(nav);
  emitNavProgress();
  return true;
}

/**
 * The core withdrew the route (ADR-05: no route to the destination is left, a step-free trip is never
 * moved onto steps). Drop its steps and walk and silence what was being said about it; the trip, its
 * destination and the traveller's position stay for the route that replaces the block.
 */
function withdrawNavGuidance(nav: RustNavState | null): void {
  cancelPendingOffRoute();
  cancelSpeech();
  clearCueAnnouncement();
  navState.route = null;
  navState.total = 0;
  navState.easeTarget = null;
  useApp.setState({ activeNavRoute: 'withdrawn', playing: false, manualPeek: false, ...(nav ? { stepIndex: nav.step_index } : {}) });
  // After the silence: the block's own warning cue is spoken.
  if (nav) setRustNavState(nav);
  emitNavProgress();
}

/**
 * `nav.start` on the route the trip shows. Null when nothing started: the core found the preview
 * stale and no route is left under the trip's constraints (or there was no route to start on).
 * The app is then back in the preview, which is planned again to show why.
 */
export function startNavTrip(opts: Parameters<typeof knzRuntime.navStart>[0]): RustNavResponse | null {
  navTripProfile = opts.profile ?? useApp.getState().profile;
  const started = knzRuntime.navStart(opts);
  if (started?.nav) return started;
  cancelPendingOffRoute();
  resetCueDispatcher();
  navState.active = false;
  navState.route = null;
  navState.easeTarget = null;
  navState.restoreProgressM = null;
  navState.restoredNavSessionId = null;
  setRustNavState(null);
  // The core cleared the stale preview's guidance: plan it again.
  knzRuntime.invalidateRoutes();
  const s = useApp.getState();
  useApp.setState({
    ...(s.preNavEndpoints ?? {}),
    mode: 'route',
    detent: 'half',
    playing: false,
    preNavEndpoints: null,
    activeNavRoute: null,
    endedNavSnapshot: null,
    navOverview: false,
    navOptionsOpen: false,
    manualPeek: false,
  });
  if (started?.outcome === 'step_free_blocked_by_outage') {
    s.showToast(STR.navStepFreeBlocked[s.lang]);
  } else if (started?.outcome === 'no_route') {
    s.showToast(STR.noRouteGeneric[s.lang]);
  }
  return null;
}

const initialStation = emptyStation();

export const useApp = create<AppState>((set, get) => ({
  locale: uiLocale(initialLang),
  lang: initialLang,
  stylePreset: initialStylePreset(),
  station: initialStation,
  storeProfiles: [],
  placeContentLoaded: false,
  contentVersion: 0,
  sceneVersion: 0,
  loadingPackage: false,
  demoBundles: [],
  activeBundleSlug: null,

  viewMode: '2d',
  preRouteViewMode: null,
  routeViewModeOverridden: false,
  explode: DEFAULT_EXPLODE,
  cutawayMode: 'single_floor',
  activeLevel: initialStation.defaultLevelId,
  bearing: 0,

  mode: 'home',
  returnMode: 'home',
  detent: 'peek',
  query: '',
  resultQuery: null,
  category: null,
  filters: NO_FILTERS,
  sort: 'near',
  selectedPoiId: null,
  selectedMapPoint: null,
  pick: null,
  mapPick: null,
  fromMapPin: null,
  toMapPin: null,

  routeFrom: 'here',
  routeTo: null,
  preNavEndpoints: null,
  activeNavRoute: null,
  navSessionId: 0,
  profile: 'fastest',
  allowStairsPreview: false,
  stepIndex: 0,
  playing: false,
  autoDemoWalk: true,
  showDemoControls: persisted<boolean>('showDemoControls', false),
  demoSpeed: 1,
  endedNavSnapshot: null,
  follow: true,
  manualPeek: false,
  previewFloors: [],
  previewLeg: null,
  headingUp: true,
  navOverview: false,
  hereNodeId: initialStation.hereNodeId,
  baseHereNodeId: initialStation.hereNodeId,
  positionAvailable: urlParams?.get('gps') !== 'off',

  blocked: [],
  rerouteNote: null,
  mySpots: mySpotStore.all(),
  recent: persisted<PoiId[]>('recent', []),
  reservations: {},
  menuOpen: false,
  opsOpen: false,
  sidebarCollapsed: false,
  endpointsOpen: false,
  navOptionsOpen: false,
  fixModalOpen: false,
  quickPicks: [],
  suggestedLevelId: null,
  zoneAmbiguous: false,
  positionAccuracyM: 0,
  positionTier: urlParams?.get('gps') !== 'off' ? 'manual' : null,
  floorLocked: true,
  floorConfidence: 1,
  relocatedSeq: 0,
  noPositionDialogOpen: false,
  zoneDialogOpen: false,
  clearPositionConfirmOpen: false,
  alertDialog: null,
  toastMessage: null,
  voicePref: persisted<VoicePreference>('voicePref', 'off'),
  termsAccepted: initialOnboarding.termsAccepted,
  tutorialSeen: initialOnboarding.tutorialSeen,
  tutorialOpen: initialOnboarding.tutorialOpen,

  setLocale(locale) {
    get().setLang(locale);
  },
  setLang(lang) {
    const locale = uiLocale(lang);
    persist('lang', lang);
    persist('locale', locale);
    if (typeof document !== 'undefined') document.documentElement.lang = lang;
    set({ lang, locale });
    if (get().placeContentLoaded) {
      // The core resolves sidecar text for one language at a time.
      const summary = knzRuntime.contentSummary(lang);
      if (summary) set({ storeProfiles: summary.records.map(recordToStoreProfile) });
    }
    if (get().mode === 'nav' && knzRuntime.hasSession()) {
      const res = knzRuntime.navSetOptions({ locale: lang, nowMs: nextNavNowMs() });
      if (res?.nav) setRustNavState(res.nav);
    }
  },
  setStylePreset(stylePreset) {
    persist('stylePreset', stylePreset);
    if (typeof document !== 'undefined') document.documentElement.dataset.style = stylePreset;
    set({ stylePreset });
  },
  setViewMode(viewMode) {
    const s = get();
    const routeViewModeOverridden = s.preRouteViewMode !== null ? true : s.routeViewModeOverridden;
    set({ viewMode, routeViewModeOverridden });
  },
  setExplode: (explode) => set({ explode }),
  setCutawayMode: (cutawayMode) => set({ cutawayMode }),
  setActiveLevel: (activeLevel) => set({ activeLevel }),
  setBearing: (bearing) => set({ bearing }),
  setDetent: (detent) => set({ detent }),
  setMenuOpen: (menuOpen) => set({ menuOpen, opsOpen: false }),
  acceptTerms: () => set(onboardingController.acceptTerms()),
  completeTutorial: () => set(onboardingController.completeTutorial()),
  openTutorial: () => set({ ...onboardingController.openTutorial(), menuOpen: false }),
  setOpsOpen: (opsOpen) => set({ opsOpen }),
  setSidebarCollapsed: (sidebarCollapsed) => set({ sidebarCollapsed }),
  setEndpointsOpen: (endpointsOpen) => set({ endpointsOpen }),
  setNavOptionsOpen: (navOptionsOpen) => set({ navOptionsOpen }),
  openFixModal: () => {
    const picks = knzRuntime.hasSession() ? knzRuntime.getQuickPicks() : [];
    set({ quickPicks: picks, fixModalOpen: true, noPositionDialogOpen: false });
  },
  closeFixModal: () => set({ fixModalOpen: false }),
  openNoPositionDialog: () => set({ noPositionDialogOpen: true }),
  closeNoPositionDialog: () => set({ noPositionDialogOpen: false }),
  openZoneDialog: () => set({ zoneDialogOpen: true }),
  closeZoneDialog: () => set({ zoneDialogOpen: false }),
  openClearPositionConfirm: () => set({ clearPositionConfirmOpen: true, fixModalOpen: false }),
  closeClearPositionConfirm: () => set({ clearPositionConfirmOpen: false }),
  clearPosition: () => {
    get().setPositionAvailable(false);
    set({ clearPositionConfirmOpen: false, fixModalOpen: false });
  },
  showAlert: (title, body) => set({ alertDialog: { title, body } }),
  dismissAlert: () => set({ alertDialog: null }),
  showToast: (text, opts) =>
    set((s) => ({
      toastMessage: {
        id: (s.toastMessage?.id ?? 0) + 1,
        text,
        action: opts?.action,
        durationMs: opts?.durationMs,
      },
    })),
  clearToast: (id) =>
    set((s) =>
      s.toastMessage?.id === id
        ? {
            toastMessage: null,
            endedNavSnapshot: s.toastMessage.action ? null : s.endedNavSnapshot,
          }
        : {},
    ),
  applyPositionEstimate: (est) => {
    if (!est) return;
    set((s) => ({
      positionAvailable: true,
      positionAccuracyM: Number.isFinite(est.accuracy_m) ? est.accuracy_m : 0,
      positionTier: est.tier,
      floorLocked: est.floor_locked,
      floorConfidence: typeof est.floor_confidence === 'number' && Number.isFinite(est.floor_confidence) ? est.floor_confidence : 1,
      suggestedLevelId: est.suggested_level_id ?? null,
      zoneAmbiguous: Boolean(est.zone_ambiguous),
      relocatedSeq: est.relocated ? s.relocatedSeq + 1 : s.relocatedSeq,
    }));
  },
  confirmFloor: (levelId) => {
    const s = get();
    if (s.mode === 'nav') {
      s.confirmNavFloor(levelId);
      return;
    }
    if (!knzRuntime.hasSession()) return;
    const posRes = knzRuntime.confirmFloorPosition(levelId, nextNavNowMs());
    const canon = s.station.levelAlias[levelId] ?? levelId;
    const est = posRes?.estimate;
    set((cur) => ({
      activeLevel: canon,
      suggestedLevelId: est?.suggested_level_id ?? null,
      zoneAmbiguous: Boolean(est?.zone_ambiguous),
      floorLocked: est?.floor_locked ?? true,
      floorConfidence: typeof est?.floor_confidence === 'number' ? est.floor_confidence : 1,
      relocatedSeq: est?.relocated ? cur.relocatedSeq + 1 : cur.relocatedSeq,
    }));
  },
  applyFixQuickPick: (item) => {
    if (!knzRuntime.hasSession()) return;
    const res = knzRuntime.applyQuickPick(item, nextNavNowMs());
    if (!res) return;
    const s = get();
    const est = res.estimate;
    const levelId = est?.level_id ?? item.level_id;
    const canon = levelId ? (s.station.levelAlias[levelId] ?? levelId) : s.activeLevel;
    const nextNodeId = est?.node_id ?? item.node_id;
    if (res.nav) {
      setRustNavState(res.nav);
    }
    set({
      fixModalOpen: false,
      noPositionDialogOpen: false,
      playing: false,
      positionAvailable: true,
      hereNodeId: nextNodeId,
      baseHereNodeId: s.mode === 'nav' ? s.baseHereNodeId : nextNodeId,
      activeLevel: canon,
      positionAccuracyM: typeof est?.accuracy_m === 'number' ? est.accuracy_m : 0,
      positionTier: est?.tier ?? 'manual',
      floorLocked: est?.floor_locked ?? true,
      floorConfidence: typeof est?.floor_confidence === 'number' ? est.floor_confidence : 1,
      suggestedLevelId: est?.suggested_level_id ?? null,
      zoneAmbiguous: Boolean(est?.zone_ambiguous),
      relocatedSeq: est?.relocated ? s.relocatedSeq + 1 : s.relocatedSeq,
      ...(res.nav ? { stepIndex: res.nav.step_index } : {}),
    });
    navState.easeTarget = null;
    if (res.route_progress) {
      navState.progress = res.route_progress.progress_m;
      // The route sync has already put `navState.route` on any route this reply replaced.
      const activeRoute = navState.route;
      if (activeRoute) {
        pointAt(activeRoute, navState.progress, navState);
        navState.placed = true;
      }
      emitNavProgress();
    }
  },
  scanAnchor: (payload, opts) => {
    const trimmed = payload.trim();
    if (!trimmed || !knzRuntime.hasSession()) return { ok: false };
    const cur = get();
    const currentLevelId = cur.activeLevel || undefined;
    const useCode = Boolean(opts?.asCode) && !trimmed.includes('://');
    const res = knzRuntime.scanAnchor(
      useCode ? { code: trimmed, currentLevelId } : { payload: trimmed, currentLevelId },
      nextNavNowMs(),
    );
    if (!res?.estimate) return { ok: false };
    const s = get();
    const est = res.estimate;
    const rawLevel = est.level_id || res.anchor?.level_id || s.activeLevel;
    const canon = rawLevel ? (s.station.levelAlias[rawLevel] ?? rawLevel) : s.activeLevel;
    const nextNodeId = est.node_id ?? res.anchor?.node_id ?? s.hereNodeId;
    const nextStation =
      nextNodeId && !s.station.nodeCoords[nextNodeId]
        ? {
            ...s.station,
            nodeCoords: {
              ...s.station.nodeCoords,
              [nextNodeId]: { id: nextNodeId, x: est.xyz[0], y: est.xyz[1], z: est.xyz[2], levelId: canon },
            },
          }
        : s.station;
    if (res.nav) {
      setRustNavState(res.nav);
    }
    set({
      station: nextStation,
      fixModalOpen: false,
      noPositionDialogOpen: false,
      playing: false,
      manualPeek: false,
      positionAvailable: true,
      hereNodeId: nextNodeId,
      baseHereNodeId: s.mode === 'nav' ? s.baseHereNodeId : nextNodeId,
      activeLevel: canon,
      positionAccuracyM: typeof est.accuracy_m === 'number' ? est.accuracy_m : 0,
      positionTier: est.tier ?? 'anchor',
      floorLocked: est.floor_locked ?? true,
      floorConfidence: typeof est.floor_confidence === 'number' ? est.floor_confidence : 1,
      suggestedLevelId: est.suggested_level_id ?? null,
      zoneAmbiguous: Boolean(est.zone_ambiguous),
      relocatedSeq: est.relocated ? s.relocatedSeq + 1 : s.relocatedSeq,
      ...(res.nav ? { stepIndex: res.nav.step_index } : {}),
    });
    navState.easeTarget = null;
    if (res.route_progress) {
      navState.progress = res.route_progress.progress_m;
      // The route sync has already put `navState.route` on any route this reply replaced.
      const activeRoute = navState.route;
      if (activeRoute) {
        pointAt(activeRoute, navState.progress, navState);
        navState.placed = true;
      }
      emitNavProgress();
    } else if (canon) {
      knzRuntime.setFloor(canon);
      knzRuntime.flyTo({ east: est.xyz[0], north: est.xyz[1], span_m: 64 });
    }
    const toPoiId = (res.to ?? res.anchor?.to ?? undefined)?.trim();
    if (toPoiId && nextStation.pois.some((p) => p.id === toPoiId)) {
      get().planRoute(toPoiId, 'here');
      return { ok: true, to: toPoiId, levelId: canon };
    }
    return { ok: true, levelId: canon };
  },
  confirmFixZone: (paid) => {
    if (!knzRuntime.hasSession()) return;
    const res = knzRuntime.confirmZonePosition(paid, nextNavNowMs());
    if (!res) return;
    const est = res.estimate;
    if (res.nav) {
      setRustNavState(res.nav);
    }
    set((s) => ({
      fixModalOpen: false,
      zoneDialogOpen: false,
      positionAccuracyM: typeof est?.accuracy_m === 'number' ? est.accuracy_m : s.positionAccuracyM,
      positionTier: est?.tier ?? s.positionTier,
      floorLocked: est?.floor_locked ?? s.floorLocked,
      floorConfidence: typeof est?.floor_confidence === 'number' ? est.floor_confidence : s.floorConfidence,
      suggestedLevelId: est?.suggested_level_id ?? null,
      zoneAmbiguous: Boolean(est?.zone_ambiguous),
      relocatedSeq: est?.relocated ? s.relocatedSeq + 1 : s.relocatedSeq,
      ...(res.nav ? { stepIndex: res.nav.step_index } : {}),
    }));
  },
  setVoicePref: (v) => {
    persist('voicePref', v);
    set({ voicePref: v });
    if (v === 'off') {
      cancelSpeech();
      clearCueAnnouncement();
    }
    if (get().mode === 'nav' && knzRuntime.hasSession()) {
      const res = knzRuntime.navSetOptions({ voice: resolveVoiceMode(v), nowMs: nextNavNowMs() });
      if (res?.nav) setRustNavState(res.nav);
    }
  },
  setPositionAvailable: (positionAvailable) =>
    set((s) => ({
      positionAvailable,
      rerouteNote: null,
      ...(positionAvailable
        ? { positionTier: s.positionTier ?? 'manual', floorLocked: true, floorConfidence: 1 }
        : {
            positionTier: null,
            positionAccuracyM: 0,
            floorLocked: false,
            floorConfidence: 0,
            suggestedLevelId: null,
            zoneAmbiguous: false,
            zoneDialogOpen: false,
          }),
    })),

  goHome: () => {
    cancelPendingOffRoute();
    const s = get();
    if (s.mode === 'nav') {
      resetCueDispatcher();
    } else {
      cancelSpeech();
    }
    set({
      ...exitRouteView(s),
      mode: 'home',
      returnMode: 'home',
      detent: 'peek',
      query: '',
      resultQuery: null,
      category: null,
      selectedPoiId: null,
      selectedMapPoint: null,
      pick: null,
      mapPick: null,
      filters: NO_FILTERS,
      playing: false,
      navOverview: false,
      preNavEndpoints: null,
      activeNavRoute: null,
      fixModalOpen: false,
      suggestedLevelId: null,
      zoneAmbiguous: false,
      hereNodeId: s.baseHereNodeId,
    });
  },
  openSearch: (pick = null) => {
    const s = get();
    if (pick === null) {
      cancelPendingOffRoute();
      if (s.mode === 'nav') {
        resetCueDispatcher();
      } else {
        cancelSpeech();
      }
    }
    set({
      ...(pick === null ? { ...exitRouteView(s), playing: false, navOverview: false, preNavEndpoints: null, activeNavRoute: null } : {}),
      mode: 'search',
      detent: 'full',
      query: '',
      pick,
      mapPick: null,
      opsOpen: false,
    });
  },
  startMapPick(target) {
    const s = get();
    if (target === 'teleport') {
      cancelPendingOffRoute();
      set({
        mapPick: 'teleport',
        pick: null,
        detent: 'peek',
        query: '',
        menuOpen: false,
        opsOpen: false,
        ...(s.mode === 'nav' ? { playing: false, navOverview: false } : {}),
      });
      return;
    }
    set({ mapPick: target, pick: null, mode: 'route', detent: 'peek', query: '', opsOpen: false });
  },
  cancelMapPick() {
    const s = get();
    set({ mapPick: null, detent: s.mode === 'home' ? 'peek' : 'half' });
  },
  resolveMapPoint(pin) {
    const s = get();
    const target = s.mapPick;
    if (!target) return;
    if (target === 'teleport' && pin.nodeId != null) {
      s.teleportHere(pin.nodeId, { id: pin.nodeId, x: pin.x, y: pin.y, z: pin.z, levelId: pin.levelId });
      return;
    }
    const next =
      target === 'from'
        ? { routeFrom: 'map' as const, fromMapPin: pin }
        : { routeTo: 'map' as const, toMapPin: pin };
    set({
      ...enterRouteView(s),
      ...next,
      mapPick: null,
      mode: 'route',
      detent: 'half',
      rerouteNote: null,
      allowStairsPreview: false,
      endpointsOpen: false,
    });
  },
  teleportHere(nodeId, coord) {
    const s = get();
    const existing = coord ?? s.station.nodeCoords[nodeId];
    const nextStation =
      coord && !s.station.nodeCoords[nodeId]
        ? { ...s.station, nodeCoords: { ...s.station.nodeCoords, [nodeId]: coord } }
        : s.station;
    cancelPendingOffRoute();
    const wasNav = s.mode === 'nav';
    if (wasNav) resetCueDispatcher();
    set({
      station: nextStation,
      hereNodeId: nodeId,
      baseHereNodeId: nodeId,
      activeLevel: existing?.levelId ?? s.activeLevel,
      positionAvailable: true,
      mapPick: null,
      rerouteNote: null,
      preNavEndpoints: null,
      ...(s.routeTo !== 'here' ? { routeFrom: 'here' as const, fromMapPin: null } : {}),
      ...(wasNav
        ? {
            mode: 'route',
            detent: 'half',
            playing: false,
            navOverview: false,
            stepIndex: 0,
            viewMode: s.routeViewModeOverridden ? s.viewMode : '3d',
          }
        : {}),
    });
  },
  resetHere() {
    const s = get();
    const defaultNode = s.station.nodeCoords[s.station.hereNodeId];
    cancelPendingOffRoute();
    const wasNav = s.mode === 'nav';
    if (wasNav) resetCueDispatcher();
    set({
      hereNodeId: s.station.hereNodeId,
      baseHereNodeId: s.station.hereNodeId,
      activeLevel: defaultNode?.levelId ?? s.station.defaultLevelId,
      mapPick: null,
      rerouteNote: null,
      preNavEndpoints: null,
      ...(wasNav
        ? {
            mode: 'route',
            detent: 'half',
            playing: false,
            navOverview: false,
            stepIndex: 0,
            viewMode: s.routeViewModeOverridden ? s.viewMode : '3d',
          }
        : {}),
    });
  },
  setQuery: (query) => set({ query }),
  submitSearch(explicit) {
    const s = get();
    const trimmed = (explicit ?? s.query).trim();
    if (!trimmed) return;
    cancelPendingOffRoute();
    set({
      ...exitRouteView(s),
      mode: 'category',
      returnMode: 'category',
      category: null,
      resultQuery: trimmed,
      detent: 'half',
      query: trimmed,
      selectedPoiId: null,
      selectedMapPoint: null,
      pick: null,
      mapPick: null,
      filters: NO_FILTERS,
      sort: 'near',
      playing: false,
      navOverview: false,
      preNavEndpoints: null,
      opsOpen: false,
    });
  },
  openCategory: (category) => {
    cancelPendingOffRoute();
    const s = get();
    set({
      ...exitRouteView(s),
      mode: 'category',
      returnMode: 'category',
      category,
      resultQuery: null,
      detent: 'half',
      query: '',
      selectedPoiId: null,
      selectedMapPoint: null,
      mapPick: null,
      filters: NO_FILTERS,
      sort: 'near',
      playing: false,
      navOverview: false,
      preNavEndpoints: null,
      opsOpen: false,
    });
  },
  setFilter: (k, v) => set((s) => ({ filters: { ...s.filters, [k]: v } })),
  resetFilters: () => set({ filters: NO_FILTERS }),
  setSort: (sort) => set({ sort }),

  selectPoi(id, opts) {
    const s = get();
    const poi = s.station.pois.find((p) => p.id === id);
    if (!poi) return;
    const recent = [id, ...s.recent.filter((x) => x !== id)].slice(0, 6);
    if (s.mode === 'search') persist('recent', recent);
    if (s.mapPick === 'teleport') {
      s.teleportHere(poi.nodeId, { id: poi.nodeId, x: poi.x, y: poi.y, z: poi.z, levelId: poi.levelId });
      return;
    }
    const endpointTarget = s.mapPick ?? s.pick;
    if (endpointTarget) {
      const next =
        endpointTarget === 'from'
          ? { routeFrom: id, ...(s.routeTo === id ? { routeTo: null } : {}) }
          : { routeTo: id, ...(s.routeFrom === id ? { routeFrom: 'here' as const } : {}) };
      set({
        ...enterRouteView(s),
        ...next,
        recent: s.mode === 'search' ? recent : s.recent,
        pick: null,
        mapPick: null,
        mode: 'route',
        detent: 'half',
        query: '',
        rerouteNote: null,
        allowStairsPreview: false,
        endpointsOpen: false,
      });
      return;
    }
    cancelPendingOffRoute();
    set({
      ...exitRouteView(s),
      selectedPoiId: id,
      selectedMapPoint: null,
      recent: s.mode === 'search' ? recent : s.recent,
      mode: 'detail',
      returnMode: s.mode === 'category' ? 'category' : s.mode === 'detail' ? s.returnMode : 'home',
      detent: 'half',
      activeLevel: opts?.keepLevel ? s.activeLevel : poi.levelId,
      playing: false,
      navOverview: false,
      preNavEndpoints: null,
      opsOpen: false,
    });
  },

  selectMapPoint(pin) {
    const s = get();
    const canonLevel = s.station.levelAlias[pin.levelId] ?? pin.levelId;
    const existing =
      (pin.savedSpotId ? mySpotStore.findById(pin.savedSpotId) : undefined) ??
      mySpotStore.findByPoint(s.station.meta.id, canonLevel, pin.x, pin.y);
    const enriched: MapPin = {
      ...pin,
      levelId: canonLevel,
      savedSpotId: existing?.id ?? pin.savedSpotId,
      name: existing?.name ?? pin.name,
    };
    cancelPendingOffRoute();
    set({
      ...exitRouteView(s),
      selectedPoiId: null,
      selectedMapPoint: enriched,
      mode: 'detail',
      returnMode: s.mode === 'category' ? 'category' : s.mode === 'detail' ? s.returnMode : 'home',
      detent: 'half',
      activeLevel: canonLevel || s.activeLevel,
      playing: false,
      navOverview: false,
      preNavEndpoints: null,
      opsOpen: false,
    });
  },

  openSavedSpot(spotId) {
    const s = get();
    const spot = mySpotStore.findById(spotId);
    if (!spot) return false;
    const resolved = resolveMySpot(spot, s.station);
    if (s.mapPick || s.pick) {
      return s.pickSavedSpotEndpoint(spotId);
    }
    if (resolved.poi) {
      s.selectPoi(resolved.poi.id);
      return true;
    }
    s.selectMapPoint({
      levelId: resolved.resolvedLevelId,
      x: resolved.eastM,
      y: resolved.northM,
      z: resolved.upM,
      name: resolved.spot.name,
      savedSpotId: resolved.spot.id,
    });
    return true;
  },

  routeToSavedSpot(spotId, profile) {
    const s = get();
    const spot = mySpotStore.findById(spotId);
    if (!spot) return;
    const resolved = resolveMySpot(spot, s.station);
    if (profile) s.setProfile(profile);
    if (resolved.poi) {
      s.planRoute(resolved.poi.id);
      return;
    }
    set({
      toMapPin: {
        levelId: resolved.resolvedLevelId,
        x: resolved.eastM,
        y: resolved.northM,
        z: resolved.upM,
        name: resolved.spot.name,
        savedSpotId: resolved.spot.id,
      },
    });
    s.planRoute('map');
  },

  startFromSavedSpot(spotId) {
    const s = get();
    const spot = mySpotStore.findById(spotId);
    if (!spot) return;
    const resolved = resolveMySpot(spot, s.station);
    if (resolved.poi) {
      set({ routeFrom: resolved.poi.id, fromMapPin: null, routeTo: null, toMapPin: null });
    } else {
      set({
        routeFrom: 'map',
        fromMapPin: {
          levelId: resolved.resolvedLevelId,
          x: resolved.eastM,
          y: resolved.northM,
          z: resolved.upM,
          name: resolved.spot.name,
          savedSpotId: resolved.spot.id,
        },
        routeTo: null,
        toMapPin: null,
      });
    }
    s.openSearch('to');
  },

  pickSavedSpotEndpoint(spotId) {
    const s = get();
    const spot = mySpotStore.findById(spotId);
    if (!spot) return false;
    const resolved = resolveMySpot(spot, s.station);
    if (s.mapPick === 'teleport') {
      if (resolved.poi) {
        s.teleportHere(resolved.poi.nodeId, {
          id: resolved.poi.nodeId,
          x: resolved.poi.x,
          y: resolved.poi.y,
          z: resolved.poi.z,
          levelId: resolved.poi.levelId,
        });
        return true;
      }
      if (knzRuntime.hasSession()) {
        const pinned = knzRuntime.pinPosition({ x: resolved.eastM, y: resolved.northM, level_id: resolved.resolvedLevelId });
        const est = pinned?.estimate;
        if (est?.node_id != null) {
          s.teleportHere(est.node_id, {
            id: est.node_id,
            x: est.xyz[0],
            y: est.xyz[1],
            z: est.xyz[2],
            levelId: s.station.levelAlias[est.level_id] ?? est.level_id,
          });
          return true;
        }
      }
      return false;
    }
    if (resolved.poi) {
      s.selectPoi(resolved.poi.id);
      return true;
    }
    const target = s.mapPick ?? s.pick;
    if (!target) return false;
    const pin: MapPin = {
      levelId: resolved.resolvedLevelId,
      x: resolved.eastM,
      y: resolved.northM,
      z: resolved.upM,
      name: resolved.spot.name,
      savedSpotId: resolved.spot.id,
    };
    const next =
      target === 'from'
        ? { routeFrom: 'map' as const, fromMapPin: pin }
        : { routeTo: 'map' as const, toMapPin: pin };
    set({
      ...enterRouteView(s),
      ...next,
      pick: null,
      mapPick: null,
      mode: 'route',
      detent: 'half',
      query: '',
      rerouteNote: null,
      allowStairsPreview: false,
      endpointsOpen: false,
    });
    return true;
  },

  back() {
    const s = get();
    if (s.mapPick) return s.cancelMapPick();
    if (s.mode === 'nav') {
      // Non-destructive step-down: never end an active route on Back/Escape.
      if (s.navOptionsOpen) {
        set({ navOptionsOpen: false });
        return;
      }
      if (s.navOverview) {
        s.setNavOverview(false);
        return;
      }
      return;
    }
    if (s.mode === 'search' && s.pick) return set({ mode: 'route', pick: null, detent: 'half', query: '' });
    if (s.mode === 'route') {
      return s.selectedPoiId || s.selectedMapPoint
        ? set({ ...exitRouteView(s), mode: 'detail', detent: 'half', rerouteNote: null })
        : s.goHome();
    }
    if (s.mode === 'detail' && s.returnMode === 'category' && (s.category || s.resultQuery)) {
      return set({ mode: 'category', detent: 'half', selectedPoiId: null, selectedMapPoint: null });
    }
    s.goHome();
  },

  planRoute(to, from = 'here') {
    const s = get();
    const sel = to !== 'here' && to !== 'map' ? to : s.selectedPoiId;
    set({
      ...enterRouteView(s),
      routeTo: to,
      routeFrom: from === to ? 'here' : from,
      selectedPoiId: sel,
      mode: 'route',
      detent: 'half',
      mapPick: null,
      preNavEndpoints: null,
      activeNavRoute: null,
      endedNavSnapshot: null,
      stepIndex: 0,
      playing: false,
      rerouteNote: null,
      allowStairsPreview: false,
      opsOpen: false,
      endpointsOpen: false,
    });
  },
  clearRoute() {
    cancelPendingOffRoute();
    const s = get();
    set({
      ...exitRouteView(s),
      routeTo: null,
      routeFrom: 'here',
      fromMapPin: null,
      toMapPin: null,
      preNavEndpoints: null,
      activeNavRoute: null,
      endedNavSnapshot: null,
      mapPick: null,
      mode: s.selectedPoiId || s.selectedMapPoint ? 'detail' : 'home',
      detent: s.selectedPoiId || s.selectedMapPoint ? 'half' : 'peek',
      stepIndex: 0,
      playing: false,
      manualPeek: false,
      previewFloors: [],
      previewLeg: null,
      navOverview: false,
      hereNodeId: s.baseHereNodeId,
      rerouteNote: null,
      allowStairsPreview: false,
      endpointsOpen: false,
    });
  },
  setProfile: (profile) => set({ profile, rerouteNote: null, allowStairsPreview: false }),
  swapEndpoints() {
    const s = get();
    if (!s.routeTo) return;
    if (s.routeFrom === s.routeTo) {
      if (
        s.routeFrom !== 'map' ||
        !s.fromMapPin ||
        !s.toMapPin ||
        (s.fromMapPin.nodeId != null && s.fromMapPin.nodeId === s.toMapPin.nodeId) ||
        (s.fromMapPin.x === s.toMapPin.x && s.fromMapPin.y === s.toMapPin.y && s.fromMapPin.levelId === s.toMapPin.levelId)
      ) {
        return;
      }
    }
    set({
      routeFrom: s.routeTo,
      routeTo: s.routeFrom,
      fromMapPin: s.toMapPin,
      toMapPin: s.fromMapPin,
      rerouteNote: null,
      allowStairsPreview: false,
    });
  },
  setAllowStairsPreview: (allowStairsPreview) => set({ allowStairsPreview }),
  startNav: () => {
    cancelPendingOffRoute();
    resetCueDispatcher();
    initVoicePref(() => get().voicePref);
    navState.restoreProgressM = null;
    navState.restoredNavSessionId = null;
    const s = get();
    set({
      mode: 'nav',
      detent: 'peek',
      stepIndex: 1,
      follow: true,
      manualPeek: false,
      previewFloors: [],
      previewLeg: null,
      headingUp: true,
      navOverview: false,
      navOptionsOpen: false,
      playing: s.autoDemoWalk,
      mapPick: null,
      opsOpen: false,
      activeNavRoute: null,
      endedNavSnapshot: null,
      navSessionId: s.navSessionId + 1,
      preNavEndpoints: {
        routeFrom: s.routeFrom,
        routeTo: s.routeTo,
        fromMapPin: s.fromMapPin,
        toMapPin: s.toMapPin,
      },
    });
  },
  endNav: () => {
    const curNav = getRustNavState();
    if (curNav?.phase.kind === 'arrived') {
      get().finishArrivalNav();
      return;
    }
    cancelPendingOffRoute();
    resetCueDispatcher();
    navState.restoredNavSessionId = null;
    const s = get();
    const wasNavigating = s.mode === 'nav';
    const withdrawn = s.activeNavRoute === 'withdrawn';
    // A blocked trip has no route to take up again: no Undo.
    const snapshot: EndedNavSnapshot | null = wasNavigating && !withdrawn
      ? {
          routeFrom: s.routeFrom,
          routeTo: s.routeTo,
          fromMapPin: s.fromMapPin,
          toMapPin: s.toMapPin,
          preNavEndpoints: s.preNavEndpoints,
          activeNavRoute: s.activeNavRoute === 'withdrawn' ? null : s.activeNavRoute,
          profile: s.profile,
          stepIndex: s.stepIndex,
          playing: s.playing,
          follow: s.follow,
          manualPeek: s.manualPeek,
          headingUp: s.headingUp,
          navOverview: s.navOverview,
          navOptionsOpen: s.navOptionsOpen,
          activeLevel: s.activeLevel,
          viewMode: s.viewMode,
          preRouteViewMode: s.preRouteViewMode,
          routeViewModeOverridden: s.routeViewModeOverridden,
          hereNodeId: s.hereNodeId,
          progressM: curNav?.progress_m ?? navState.progress,
        }
      : null;
    if (knzRuntime.hasSession() && curNav != null) {
      knzRuntime.navEnd(nextNavNowMs());
    }
    if (s.activeNavRoute !== null) {
      // Mid-trip Rust replans replaced (or withdrew) Rust's active route without bumping `routeEpoch`;
      // clear the stale shortened route and invalidate `routeMemo` so Preview re-plans cleanly.
      knzRuntime.clearRoute();
    }
    setRustNavState(null);
    set({
      ...(s.preNavEndpoints ?? {}),
      preNavEndpoints: null,
      activeNavRoute: null,
      endedNavSnapshot: snapshot,
      mode: 'route',
      detent: 'half',
      playing: false,
      manualPeek: false,
      navOverview: false,
      navOptionsOpen: false,
      fixModalOpen: false,
      suggestedLevelId: null,
      zoneAmbiguous: false,
      mapPick: null,
      stepIndex: 0,
      hereNodeId: s.baseHereNodeId,
      viewMode: s.routeViewModeOverridden ? s.viewMode : '3d',
    });
    if (snapshot) {
      get().showToast(STR.routeEnded[s.lang], {
        durationMs: ROUTE_ENDED_UNDO_DURATION_MS,
        action: {
          label: STR.undo[s.lang],
          onAction: () => get().undoEndNav(),
        },
      });
    }
  },
  undoEndNav: () => {
    const s = get();
    const snap = s.endedNavSnapshot;
    if (!snap) return;
    cancelPendingOffRoute();
    resetCueDispatcher();
    initVoicePref(() => get().voicePref);
    navState.easeTarget = null;
    navState.progress = snap.progressM;
    navState.restoreProgressM = snap.progressM;
    const nextNavSessionId = s.navSessionId + 1;
    if (snap.activeNavRoute) {
      navState.route = snap.activeNavRoute.route;
      navState.total = snap.activeNavRoute.route.cumulative[snap.activeNavRoute.route.cumulative.length - 1] ?? 0;
      pointAt(snap.activeNavRoute.route, snap.progressM, navState);
      navState.placed = true;
    }
    set({
      routeFrom: snap.routeFrom,
      routeTo: snap.routeTo,
      fromMapPin: snap.fromMapPin,
      toMapPin: snap.toMapPin,
      preNavEndpoints: snap.preNavEndpoints,
      activeNavRoute: snap.activeNavRoute,
      endedNavSnapshot: null,
      toastMessage: null,
      profile: snap.profile,
      mode: 'nav',
      detent: 'peek',
      stepIndex: snap.stepIndex,
      playing: snap.playing,
      follow: snap.follow,
      manualPeek: snap.manualPeek,
      headingUp: snap.headingUp,
      navOverview: snap.navOverview,
      navOptionsOpen: snap.navOptionsOpen,
      activeLevel: snap.activeLevel,
      viewMode: snap.viewMode,
      preRouteViewMode: snap.preRouteViewMode,
      routeViewModeOverridden: snap.routeViewModeOverridden,
      hereNodeId: snap.hereNodeId,
      navSessionId: nextNavSessionId,
    });
    // Started once the trip is back, so a route the core replans on start replaces the snapshot's.
    if (knzRuntime.hasSession()) {
      const started = startNavTrip({
        mode: 'live',
        locale: s.lang,
        voice: resolveVoiceMode(s.voicePref),
        profile: snap.activeNavRoute?.profile ?? snap.profile,
        demoSpeed: s.demoSpeed,
        nowMs: nextNavNowMs(),
      });
      if (!started) return;
      const scrubbed = knzRuntime.scrubPosition({ progress_m: navState.progress });
      let latestNav = scrubbed?.nav ?? started.nav;
      if (!snap.playing && latestNav && latestNav.phase.kind !== 'arrived') {
        const paused = knzRuntime.navPause(nextNavNowMs());
        if (paused?.nav) latestNav = paused.nav;
      }
      if (latestNav) setRustNavState(latestNav);
      navState.restoredNavSessionId = nextNavSessionId;
    } else {
      navState.restoredNavSessionId = null;
    }
    emitNavProgress();
  },
  finishArrivalNav: (opts) => {
    cancelPendingOffRoute();
    resetCueDispatcher();
    navState.restoredNavSessionId = null;
    const s = get();
    const rustNav = getRustNavState();
    const destPoi =
      s.routeTo && s.routeTo !== 'here' && s.routeTo !== 'map'
        ? s.station.pois.find((p) => p.id === s.routeTo)
        : undefined;
    const destPin = s.routeTo === 'map' ? s.toMapPin : null;
    const arrivalLevelRaw = rustNav?.arrival?.level.level_id ?? destPoi?.levelId ?? destPin?.levelId ?? s.activeLevel;
    const destLevel = (arrivalLevelRaw && (s.station.levelAlias[arrivalLevelRaw] ?? arrivalLevelRaw)) || s.activeLevel;
    const east = navState.placed ? navState.x : (destPoi?.x ?? destPin?.x);
    const north = navState.placed ? navState.y : (destPoi?.y ?? destPin?.y);
    const arrivedNodeId = destPoi?.nodeId ?? destPin?.nodeId ?? s.hereNodeId;
    const openDetails = Boolean(opts?.openDetails && destPoi);

    if (knzRuntime.hasSession()) {
      if (rustNav != null) {
        knzRuntime.navEnd(nextNavNowMs());
      }
      knzRuntime.clearRoute();
    }
    setRustNavState(null);

    // Preserve destination floor, current 2D/3D view mode, and current compass heading.
    set({
      preRouteViewMode: null,
      routeViewModeOverridden: false,
      viewMode: s.viewMode,
      activeLevel: destLevel,
      routeTo: null,
      routeFrom: 'here',
      fromMapPin: null,
      toMapPin: null,
      preNavEndpoints: null,
      activeNavRoute: null,
      endedNavSnapshot: null,
      mapPick: null,
      selectedPoiId: openDetails && destPoi ? destPoi.id : null,
      selectedMapPoint: null,
      mode: openDetails && destPoi ? 'detail' : 'home',
      detent: openDetails && destPoi ? 'half' : 'peek',
      stepIndex: 0,
      playing: false,
      follow: false,
      manualPeek: false,
      previewFloors: [],
      previewLeg: null,
      navOverview: false,
      navOptionsOpen: false,
      fixModalOpen: false,
      suggestedLevelId: null,
      zoneAmbiguous: false,
      hereNodeId: arrivedNodeId,
      baseHereNodeId: arrivedNodeId,
      rerouteNote: null,
      allowStairsPreview: false,
      endpointsOpen: false,
    });

    if (knzRuntime.hasSession() && !openDetails) {
      knzRuntime.clearSelection();
      if (destLevel) knzRuntime.setFloor(destLevel);
      knzRuntime.flyTo({
        ...(east != null && Number.isFinite(east) ? { east } : {}),
        ...(north != null && Number.isFinite(north) ? { north } : {}),
        span_m: ARRIVAL_EXIT_SPAN_M,
        duration_ms: ARRIVAL_EXIT_DURATION_MS,
      });
    }
  },
  setStep: (stepIndex) => set({ stepIndex, follow: true, navOverview: false }),
  setPlaying: (playing) => {
    const s = get();
    // A withdrawn route has nothing to walk until another replaces it.
    if (playing && s.mode === 'nav' && s.activeNavRoute === 'withdrawn') return;
    if (!playing) cancelSpeech();
    set({ playing, follow: playing && !s.navOverview ? true : s.follow });
    if (s.mode === 'nav' && knzRuntime.hasSession()) {
      const cur = getRustNavState();
      if (cur && cur.phase.kind !== 'arrived' && cur.phase.kind !== 'ended') {
        if (!playing && cur.phase.kind !== 'paused') {
          const res = knzRuntime.navPause(nextNavNowMs());
          if (res?.nav) setRustNavState(res.nav);
        } else if (playing && cur.phase.kind === 'paused') {
          const res = knzRuntime.navResume(nextNavNowMs());
          if (res?.nav) setRustNavState(res.nav);
        }
      }
    }
  },
  setAutoDemoWalk: (autoDemoWalk) => set({ autoDemoWalk }),
  setShowDemoControls: (showDemoControls) => {
    persist('showDemoControls', showDemoControls);
    set({ showDemoControls });
  },
  setDemoSpeed: (demoSpeed) => {
    set({ demoSpeed });
    if (get().mode === 'nav' && knzRuntime.hasSession()) {
      const res = knzRuntime.navSetOptions({ demoSpeed, nowMs: nextNavNowMs() });
      if (res?.nav) setRustNavState(res.nav);
    }
  },
  setFollow: (follow) =>
    set((s) => ({
      follow,
      manualPeek: follow ? false : s.manualPeek,
      navOverview: follow ? false : s.navOverview,
    })),
  peekFloor: (levelId) =>
    set((s) => {
      const canon = s.station.levelAlias[levelId] ?? levelId;
      if (s.mode === 'nav') {
        return { activeLevel: canon, follow: false, manualPeek: true };
      }
      return { activeLevel: canon };
    }),
  setPreviewFloors: (previewFloors) => set({ previewFloors }),
  setPreviewLeg: (previewLeg) => set({ previewLeg }),
  setHeadingUp: (headingUp) => set((s) => ({ headingUp, navOverview: headingUp ? false : s.navOverview })),
  setNavOverview: (navOverview) =>
    set(
      navOverview
        ? { navOverview: true, follow: false, headingUp: false }
        : { navOverview: false, follow: true, manualPeek: false, headingUp: true },
    ),
  stepNav(delta) {
    if (!knzRuntime.hasSession()) return;
    const nowMs = nextNavNowMs();
    const res = delta > 0 ? knzRuntime.navStepNext(nowMs) : knzRuntime.navStepPrev(nowMs);
    if (!res?.nav) return;
    navState.easeTarget = null;
    navState.progress = res.nav.progress_m;
    const scrubbed = knzRuntime.scrubPosition({ progress_m: res.nav.progress_m });
    const latestNav = scrubbed?.nav ?? res.nav;
    setRustNavState(latestNav);
    const estLevel = scrubbed?.estimate?.level_id;
    const s = get();
    const canonLevel = estLevel ? (s.station.levelAlias[estLevel] ?? estLevel) : s.activeLevel;
    set({
      playing: false,
      stepIndex: latestNav.step_index,
      activeLevel: canonLevel,
      follow: true,
      navOverview: false,
    });
    emitNavProgress();
  },
  confirmNavFloor(levelId) {
    if (!knzRuntime.hasSession()) return;
    const posRes = knzRuntime.confirmFloorPosition(levelId, nextNavNowMs());
    if (posRes?.estimate) {
      set({
        suggestedLevelId: posRes.estimate.suggested_level_id ?? null,
        zoneAmbiguous: Boolean(posRes.estimate.zone_ambiguous),
      });
    }
    const res = knzRuntime.navConfirmFloor(levelId, nextNavNowMs());
    if (!res) {
      // The core could not place the traveller on that floor: position, trip and route are unchanged.
      get().openFixModal();
      return;
    }
    const s = get();
    const canon = s.station.levelAlias[levelId] ?? levelId;
    applyNavReplan(set, get, res, { activeLevel: canon });
  },
  acceptNavReroute() {
    if (!knzRuntime.hasSession()) return;
    const res = knzRuntime.navAcceptReroute(nextNavNowMs());
    applyNavReplan(set, get, res);
    // "Try again" on a blocked trip that still finds no route: say so; the trip stays blocked.
    if (res?.nav?.phase.kind === 'blocked' && res.outcome && res.outcome !== 'route') {
      const { lang, showToast } = get();
      showToast((res.outcome === 'step_free_blocked_by_outage' ? STR.navStepFreeBlocked : STR.noRouteGeneric)[lang]);
    }
  },
  declineNavReroute() {
    if (!knzRuntime.hasSession()) return;
    const res = knzRuntime.navDeclineReroute(nextNavNowMs());
    if (res?.nav) {
      setRustNavState(res.nav);
    }
  },
  confirmNavArrival() {
    if (!knzRuntime.hasSession()) return;
    const res = knzRuntime.navConfirmArrival(nextNavNowMs());
    if (res?.nav) {
      setRustNavState(res.nav);
      set({ playing: false, stepIndex: res.nav.step_index });
    }
  },
  setMidTripProfile(profile) {
    if (!knzRuntime.hasSession()) {
      set({ profile });
      return null;
    }
    const res = knzRuntime.navSetOptions({ profile, nowMs: nextNavNowMs() });
    if (!res) return null;
    if (res.nav) setRustNavState(res.nav);
    if (res.outcome && res.outcome !== 'route') {
      // ADR-05: keep active trip and current profile intact on any refusal (`step_free_blocked_by_outage` or `no_route`).
      return res.outcome;
    }
    applyNavReplan(set, get, res, { profile, clearRerouteNote: true });
    return res.outcome ?? 'route';
  },

  rerouteAround(connectorId, fromNodeId, prevElevators) {
    cancelPendingOffRoute();
    const s = get();
    const node = s.station.nodeCoords[fromNodeId];
    const priorHere = s.routeTo === 'here' ? s.station.nodeCoords[s.hereNodeId] : undefined;
    const preserveDest = priorHere
      ? { toMapPin: { nodeId: priorHere.id, levelId: priorHere.levelId, x: priorHere.x, y: priorHere.y, z: priorHere.z }, routeTo: 'map' as const }
      : {};
    const restart =
      !s.positionAvailable && node
        ? { fromMapPin: { nodeId: node.id, levelId: node.levelId, x: node.x, y: node.y, z: node.z }, routeFrom: 'map' as const }
        : { hereNodeId: fromNodeId, routeFrom: s.positionAvailable ? ('here' as const) : s.routeFrom };
    const nextBlocked = s.blocked.includes(connectorId) ? s.blocked : [...s.blocked, connectorId];
    knzRuntime.syncBlockedAssets(nextBlocked);
    set({
      ...preserveDest,
      ...restart,
      blocked: nextBlocked,
      activeNavRoute: null,
      navSessionId: s.navSessionId + 1,
      stepIndex: 1,
      playing: s.mode === 'nav' && s.playing,
      navOverview: false,
      rerouteNote: { blockedId: connectorId, prevElevators },
      allowStairsPreview: false,
    });
  },
  rerouteFromNode(fromNodeId, coord) {
    cancelPendingOffRoute();
    const s = get();
    const node = coord ?? s.station.nodeCoords[fromNodeId];
    const priorHere = s.routeTo === 'here' ? s.station.nodeCoords[s.hereNodeId] : undefined;
    const preserveDest = priorHere
      ? { toMapPin: { nodeId: priorHere.id, levelId: priorHere.levelId, x: priorHere.x, y: priorHere.y, z: priorHere.z }, routeTo: 'map' as const }
      : {};
    const restart =
      !s.positionAvailable && node
        ? { fromMapPin: { nodeId: node.id, levelId: node.levelId, x: node.x, y: node.y, z: node.z }, routeFrom: 'map' as const }
        : { hereNodeId: fromNodeId, routeFrom: 'here' as const };
    set({
      ...preserveDest,
      ...restart,
      activeNavRoute: null,
      navSessionId: s.navSessionId + 1,
      stepIndex: 1,
      playing: s.mode === 'nav' && s.autoDemoWalk,
      follow: true,
      navOverview: false,
      activeLevel: node?.levelId ?? s.activeLevel,
      allowStairsPreview: false,
    });
  },

  toggleBlocked(id, prevElevators) {
    const s = get();
    const on = !s.blocked.includes(id);
    const nextBlocked = on ? [...s.blocked, id] : s.blocked.filter((b) => b !== id);
    knzRuntime.syncBlockedAssets(nextBlocked);
    set({
      blocked: nextBlocked,
      rerouteNote: on ? { blockedId: id, prevElevators } : null,
      allowStairsPreview: false,
    });
  },
  resetDemo() {
    cancelPendingOffRoute();
    const s = get();
    knzRuntime.syncBlockedAssets([]);
    set({
      blocked: [],
      rerouteNote: null,
      reservations: {},
      hereNodeId: s.station.hereNodeId,
      baseHereNodeId: s.station.hereNodeId,
      allowStairsPreview: false,
      positionAvailable: true,
    });
  },
  toggleSavePoi(id) {
    const s = get();
    const poi = s.station.pois.find((p) => p.id === id);
    if (!poi) {
      const existing = mySpotStore.findByPoi(s.station.meta.id, id);
      if (existing) {
        mySpotStore.remove(existing.id);
        set({ mySpots: mySpotStore.all() });
        return { status: 'removed', spot: existing };
      }
      return { status: 'limit_reached', limit: 10 };
    }
    const res = mySpotStore.togglePoi({
      stationId: s.station.meta.id,
      poiId: poi.id,
      levelId: s.station.levelAlias[poi.levelId] ?? poi.levelId,
      eastM: poi.x,
      northM: poi.y,
      upM: poi.z,
      name: pickL10n(poi.name, s.lang),
    });
    set({ mySpots: mySpotStore.all() });
    return res;
  },
  toggleSavePoint(pin) {
    const s = get();
    const canonLevel = s.station.levelAlias[pin.levelId] ?? pin.levelId;
    const named =
      s.station.floors.find((f) => f.levelId === canonLevel) ??
      s.station.offRailLevels?.find((f) => f.levelId === canonLevel || f.levelId === pin.levelId);
    const floor = named?.shortName || canonLevel;
    const defaultName = pin.name?.trim() || formatStr('mapPinOnFloor', s.lang, { floor });
    const res = mySpotStore.togglePoint({
      stationId: s.station.meta.id,
      levelId: canonLevel,
      eastM: pin.x,
      northM: pin.y,
      upM: pin.z,
      name: defaultName,
      savedSpotId: pin.savedSpotId,
    });
    const nextSelected =
      s.selectedMapPoint &&
      ((Boolean(pin.savedSpotId) && s.selectedMapPoint.savedSpotId === pin.savedSpotId) ||
        (s.selectedMapPoint.levelId === canonLevel &&
          Math.hypot(s.selectedMapPoint.x - pin.x, s.selectedMapPoint.y - pin.y) < 0.5))
        ? res.status === 'saved' || res.status === 'updated'
          ? { ...s.selectedMapPoint, savedSpotId: res.spot.id, name: res.spot.name }
          : res.status === 'removed'
            ? { ...s.selectedMapPoint, savedSpotId: undefined, name: undefined }
            : s.selectedMapPoint
        : s.selectedMapPoint;
    set({ mySpots: mySpotStore.all(), selectedMapPoint: nextSelected });
    return res;
  },
  renameMySpot(spotId, name) {
    const clean = sanitizeSpotName(name);
    if (!clean) return null;
    const updated = mySpotStore.rename(spotId, clean);
    if (!updated) return null;
    set((s) => ({
      mySpots: mySpotStore.all(),
      selectedMapPoint:
        s.selectedMapPoint?.savedSpotId === spotId
          ? { ...s.selectedMapPoint, name: updated.name }
          : s.selectedMapPoint,
    }));
    return updated;
  },
  removeMySpot(spotId) {
    const removed = mySpotStore.remove(spotId);
    if (!removed) return null;
    set((s) => ({
      mySpots: mySpotStore.all(),
      selectedMapPoint:
        s.selectedMapPoint?.savedSpotId === spotId
          ? { ...s.selectedMapPoint, savedSpotId: undefined, name: undefined }
          : s.selectedMapPoint,
    }));
    return removed;
  },
  restoreMySpot(spot, index) {
    const ok = mySpotStore.restore(spot, index);
    if (ok) set({ mySpots: mySpotStore.all() });
    return ok;
  },
  setReservation(poiId, size) {
    set((s) => {
      const next = { ...s.reservations };
      if (size) next[poiId] = size;
      else delete next[poiId];
      return { reservations: next };
    });
  },

  setLoadingPackage: (loadingPackage) => set({ loadingPackage }),
  setDemoBundles: (demoBundles) => set({ demoBundles }),
  setStoreProfiles: (storeProfiles) =>
    set({
      storeProfiles: storeProfiles.map((p) => ({
        ...p,
        hero_image: resolveHeroImageUrl(p.hero_image),
      })),
    }),
  loadPlaceContent(bytes) {
    knzRuntime.loadSidecar(bytes);
    const summary = knzRuntime.contentSummary(get().lang);
    if (!summary) throw new Error('content.summary failed');
    heroPhotos.clear();
    set((s) => ({
      storeProfiles: summary.records.map(recordToStoreProfile),
      placeContentLoaded: true,
      contentVersion: s.contentVersion + 1,
      filters: { ...s.filters, badge: null },
    }));
    return summary;
  },
  clearPlaceContent() {
    knzRuntime.clearSidecar();
    heroPhotos.clear();
    const station = get().station;
    set((s) => ({
      storeProfiles: station.meta.source === 'synthetic' ? SYNTHETIC_STORE_PROFILES : [],
      placeContentLoaded: false,
      contentVersion: s.contentVersion + 1,
      filters: { ...s.filters, badge: null },
    }));
  },
  usePackage(station, bundleSlug = null) {
    cancelPendingOffRoute();
    // A new station opens a new core session, which starts without a sidecar.
    heroPhotos.clear();
    const s = get();
    if (s.mode === 'nav') resetCueDispatcher();
    // Simulated locker availability is a dev-build demo. The check is a build-time
    // constant, so a release bundle carries no generator at all.
    const devBuild = import.meta.env ? import.meta.env.DEV === true : false;
    const hydratedStation = devBuild ? hydrateStationLockers(station, undefined, undefined, true) : station;
    const fallbackProfiles = hydratedStation.meta.source === 'synthetic' ? SYNTHETIC_STORE_PROFILES : [];
    const nextSceneVersion = s.sceneVersion + 1;
    set({
      ...exitRouteView(s),
      station: hydratedStation,
      storeProfiles: fallbackProfiles,
      placeContentLoaded: false,
      contentVersion: s.contentVersion + 1,
      sceneVersion: nextSceneVersion,
      activeBundleSlug: bundleSlug,
      activeLevel: hydratedStation.defaultLevelId,
      hereNodeId: hydratedStation.hereNodeId,
      baseHereNodeId: hydratedStation.hereNodeId,
      mode: 'home',
      detent: 'peek',
      selectedPoiId: null,
      selectedMapPoint: null,
      pick: null,
      mapPick: null,
      routeTo: null,
      routeFrom: 'here',
      fromMapPin: null,
      toMapPin: null,
      preNavEndpoints: null,
      activeNavRoute: null,
      endedNavSnapshot: null,
      allowStairsPreview: false,
      category: null,
      resultQuery: null,
      query: '',
      blocked: [],
      rerouteNote: null,
      playing: false,
      manualPeek: false,
      previewFloors: [],
      previewLeg: null,
      navOverview: false,
      fixModalOpen: false,
      quickPicks: [],
      suggestedLevelId: null,
      zoneAmbiguous: false,
      loadingPackage: false,
      menuOpen: false,
      opsOpen: false,
    });
    if (typeof window !== 'undefined') {
      void fetchStoreSidecar(hydratedStation.meta.id).then((profiles) => {
        if (get().sceneVersion !== nextSceneVersion || get().placeContentLoaded) return;
        if (profiles.length > 0) get().setStoreProfiles(profiles);
      });
      if (devBuild) {
        void defaultLockerTelemetryProvider.fetchStationLockers(hydratedStation.meta.id).then((overrides) => {
          if (get().sceneVersion !== nextSceneVersion || overrides.size === 0) return;
          set((st) =>
            st.sceneVersion === nextSceneVersion ? { station: hydrateStationLockers(st.station, overrides) } : st,
          );
        });
      }
    }
  },
}));

/* ────────────────────── monotonic package load guard ────────────────────── */

let packageLoadGeneration = 0;
let activeLoadController: AbortController | null = null;

export interface PackageLoadTicket {
  gen: number;
  signal: AbortSignal;
}

/** Start a new package load, aborting and superseding any in-flight load immediately. */
export function beginPackageLoad(): PackageLoadTicket {
  activeLoadController?.abort();
  const controller = new AbortController();
  activeLoadController = controller;
  const gen = ++packageLoadGeneration;
  useApp.setState({ loadingPackage: true });
  return { gen, signal: controller.signal };
}

export function isCurrentPackageLoad(gen: number): boolean {
  return gen === packageLoadGeneration;
}

export function finishPackageLoad(gen: number): void {
  if (gen !== packageLoadGeneration) return;
  activeLoadController = null;
  useApp.setState({ loadingPackage: false });
}

export function cancelPackageLoads(): void {
  packageLoadGeneration++;
  activeLoadController?.abort();
  activeLoadController = null;
  if (useApp.getState().loadingPackage) {
    useApp.setState({ loadingPackage: false });
  }
}

if (typeof document !== 'undefined') {
  const s = useApp.getState();
  document.documentElement.lang = s.lang;
  document.documentElement.dataset.style = s.stylePreset;
}
