import { create } from 'zustand';
import { defaultLockerTelemetryProvider, hydrateStationLockers } from '../data/lockerTelemetry.ts';
import { sakuramachiCentral } from '../data/sakuramachi.ts';
import type { StationPlan } from '../data/plan.ts';
import { fetchStoreSidecar, resolveHeroImageUrl, SYNTHETIC_STORE_PROFILES, type StoreProfile } from '../data/storePages.ts';
import type { CategoryId, Locale, LockerSize, PoiId, RouteProfile, Station } from '../domain/types.ts';
import type { SceneContent } from '../scene/content.ts';
import type { ViewMode } from '../scene/engine.ts';

export type SheetMode = 'home' | 'search' | 'category' | 'detail' | 'route' | 'nav';
export type Detent = 'peek' | 'half' | 'full';
export type CategoryKey = CategoryId | 'saved';
export type SortKey = 'near' | 'name' | 'vacancy';
export type StylePreset = 'evolved' | 'reference';

export interface Filters {
  thisFloor: boolean;
  zone: 'paid' | 'unpaid' | null;
  open: boolean;
  vacant: boolean;
  accessible: boolean;
}

const NO_FILTERS: Filters = { thisFloor: false, zone: null, open: false, vacant: false, accessible: false };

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

const fixture = sakuramachiCentral();
const urlParams = typeof location !== 'undefined' ? new URLSearchParams(location.search) : null;
const urlLang = urlParams?.get('lang') ?? null;
const urlStyle = urlParams?.get('style') ?? null;

const initialStylePreset = (): StylePreset => {
  if (urlStyle === 'reference' || urlStyle === 'evolved') return urlStyle;
  const saved = persisted<string>('stylePreset', 'evolved');
  return saved === 'reference' ? 'reference' : 'evolved';
};

export interface MapPin {
  nodeId: number;
  levelId: string;
  x: number;
  y: number;
  z: number;
}

export type RouteEndpoint = 'here' | 'map' | PoiId;

export interface AppState {
  locale: Locale;
  stylePreset: StylePreset;
  station: Station;
  /** Declarative plan for the synthetic station; null when a package supplies GLBs. */
  plan: StationPlan | null;
  packageContent: SceneContent | null;
  storeProfiles: StoreProfile[];
  sceneVersion: number;
  loadingPackage: boolean;

  viewMode: ViewMode;
  explode: number;
  activeLevel: string;
  bearing: number;

  mode: SheetMode;
  /** Where "back" returns to from detail / route. */
  returnMode: SheetMode;
  detent: Detent;
  query: string;
  category: CategoryKey | null;
  filters: Filters;
  sort: SortKey;
  selectedPoiId: PoiId | null;
  /** Non-null while search is choosing a route endpoint. */
  pick: 'from' | 'to' | null;
  /** Non-null while the user is tapping the map to pick a route endpoint. */
  mapPick: 'from' | 'to' | null;
  fromMapPin: MapPin | null;
  toMapPin: MapPin | null;

  routeFrom: RouteEndpoint;
  routeTo: RouteEndpoint | null;
  profile: RouteProfile;
  /** Explicit, user-requested view of a non-step-free alternative. */
  allowStairsPreview: boolean;
  stepIndex: number;
  playing: boolean;
  follow: boolean;
  hereNodeId: number;
  /**
   * False when the device has no position fix (deep underground, permission denied).
   * Nothing may then claim a walking time "from here", and a route needs an explicit origin.
   */
  positionAvailable: boolean;

  blocked: string[];
  /** Set when an outage changed the route under the user. */
  rerouteNote: { blockedId: string } | null;
  saved: PoiId[];
  savedNames: Record<PoiId, string>;
  recent: PoiId[];
  reservations: Record<PoiId, LockerSize>;
  menuOpen: boolean;
  opsOpen: boolean;
  /** Desktop only: the sidebar is slid away and the map has the whole window. */
  sidebarCollapsed: boolean;
  /** Phone only: the route endpoint editor is unfolded over the one-line summary. */
  endpointsOpen: boolean;

  setLocale(l: Locale): void;
  setStylePreset(s: StylePreset): void;
  setViewMode(m: ViewMode): void;
  setExplode(k: number): void;
  setActiveLevel(id: string): void;
  setBearing(b: number): void;
  setDetent(d: Detent): void;
  setMenuOpen(o: boolean): void;
  setOpsOpen(o: boolean): void;
  setSidebarCollapsed(c: boolean): void;
  setEndpointsOpen(o: boolean): void;
  setPositionAvailable(v: boolean): void;

  goHome(): void;
  openSearch(pick?: 'from' | 'to' | null): void;
  startMapPick(target: 'from' | 'to'): void;
  cancelMapPick(): void;
  resolveMapPoint(pin: MapPin): void;
  setQuery(q: string): void;
  openCategory(c: CategoryKey): void;
  setFilter<K extends keyof Filters>(k: K, v: Filters[K]): void;
  resetFilters(): void;
  setSort(s: SortKey): void;
  selectPoi(id: PoiId, opts?: { keepLevel?: boolean }): void;
  back(): void;

  planRoute(to: RouteEndpoint, from?: RouteEndpoint): void;
  setProfile(p: RouteProfile): void;
  swapEndpoints(): void;
  setAllowStairsPreview(v: boolean): void;
  startNav(): void;
  endNav(): void;
  setStep(i: number): void;
  setPlaying(p: boolean): void;
  setFollow(f: boolean): void;
  rerouteAround(connectorId: string, fromNodeId: number): void;

  toggleBlocked(id: string): void;
  resetDemo(): void;
  toggleSaved(id: PoiId): boolean;
  /** Undo a removal: the spot goes back to the position it held in the list. */
  restoreSaved(id: PoiId, index: number): void;
  renameSaved(id: PoiId, name: string): void;
  setReservation(poiId: PoiId, size: LockerSize | null): void;

  setLoadingPackage(v: boolean): void;
  setStoreProfiles(profiles: StoreProfile[]): void;
  usePackage(station: Station, content: SceneContent): void;
  useSynthetic(): void;
}

export const useApp = create<AppState>((set, get) => ({
  locale: urlLang === 'en' || urlLang === 'ja' ? urlLang : persisted<Locale>('locale', 'ja'),
  stylePreset: initialStylePreset(),
  station: fixture.station,
  plan: fixture.plan,
  packageContent: null,
  storeProfiles: SYNTHETIC_STORE_PROFILES,
  sceneVersion: 0,
  loadingPackage: false,

  viewMode: '2d',
  explode: 1.6,
  activeLevel: fixture.station.defaultLevelId,
  bearing: 0,

  mode: 'home',
  returnMode: 'home',
  detent: 'peek',
  query: '',
  category: null,
  filters: NO_FILTERS,
  sort: 'near',
  selectedPoiId: null,
  pick: null,
  mapPick: null,
  fromMapPin: null,
  toMapPin: null,

  routeFrom: 'here',
  routeTo: null,
  profile: 'fastest',
  allowStairsPreview: false,
  stepIndex: 0,
  playing: false,
  follow: true,
  hereNodeId: fixture.station.hereNodeId,
  positionAvailable: urlParams?.get('gps') !== 'off',

  blocked: [],
  rerouteNote: null,
  saved: persisted<PoiId[]>('saved', []),
  savedNames: persisted<Record<PoiId, string>>('savedNames', {}),
  recent: persisted<PoiId[]>('recent', []),
  reservations: {},
  menuOpen: false,
  opsOpen: false,
  sidebarCollapsed: false,
  endpointsOpen: false,

  setLocale(locale) {
    persist('locale', locale);
    if (typeof document !== 'undefined') document.documentElement.lang = locale;
    set({ locale });
  },
  setStylePreset(stylePreset) {
    persist('stylePreset', stylePreset);
    if (typeof document !== 'undefined') document.documentElement.dataset.style = stylePreset;
    set({ stylePreset });
  },
  setViewMode: (viewMode) => set({ viewMode }),
  setExplode: (explode) => set({ explode }),
  setActiveLevel: (activeLevel) => set({ activeLevel }),
  setBearing: (bearing) => set({ bearing }),
  setDetent: (detent) => set({ detent }),
  setMenuOpen: (menuOpen) => set({ menuOpen, opsOpen: false }),
  setOpsOpen: (opsOpen) => set({ opsOpen }),
  setSidebarCollapsed: (sidebarCollapsed) => set({ sidebarCollapsed }),
  setEndpointsOpen: (endpointsOpen) => set({ endpointsOpen }),
  setPositionAvailable: (positionAvailable) => set({ positionAvailable, rerouteNote: null }),

  goHome: () =>
    set({ mode: 'home', returnMode: 'home', detent: 'peek', query: '', category: null, selectedPoiId: null, pick: null, mapPick: null, filters: NO_FILTERS, playing: false }),
  openSearch: (pick = null) => set({ mode: 'search', detent: 'full', query: '', pick, mapPick: null, opsOpen: false }),
  startMapPick: (target) => set({ mapPick: target, pick: null, mode: 'route', detent: 'peek', query: '', opsOpen: false }),
  cancelMapPick: () => set({ mapPick: null, detent: 'half' }),
  resolveMapPoint(pin) {
    const s = get();
    const target = s.mapPick;
    if (!target) return;
    const next =
      target === 'from'
        ? { routeFrom: 'map' as const, fromMapPin: pin }
        : { routeTo: 'map' as const, toMapPin: pin };
    set({ ...next, mapPick: null, mode: 'route', detent: 'half', rerouteNote: null, allowStairsPreview: false, endpointsOpen: false });
  },
  setQuery: (query) => set({ query }),
  openCategory: (category) =>
    set({ mode: 'category', returnMode: 'category', category, detent: 'half', query: '', selectedPoiId: null, mapPick: null, filters: NO_FILTERS, sort: 'near', opsOpen: false }),
  setFilter: (k, v) => set((s) => ({ filters: { ...s.filters, [k]: v } })),
  resetFilters: () => set({ filters: NO_FILTERS }),
  setSort: (sort) => set({ sort }),

  selectPoi(id, opts) {
    const s = get();
    const poi = s.station.pois.find((p) => p.id === id);
    if (!poi) return;
    const recent = [id, ...s.recent.filter((x) => x !== id)].slice(0, 6);
    if (s.mode === 'search') persist('recent', recent);
    // Tapping a POI while picking an endpoint on the map or in search resolves straight into the planner.
    const endpointTarget = s.mapPick ?? s.pick;
    if (endpointTarget) {
      const next =
        endpointTarget === 'from'
          ? { routeFrom: id, ...(s.routeTo === id ? { routeTo: null } : {}) }
          : { routeTo: id, ...(s.routeFrom === id ? { routeFrom: 'here' as const } : {}) };
      set({ ...next, recent: s.mode === 'search' ? recent : s.recent, pick: null, mapPick: null, mode: 'route', detent: 'half', query: '', rerouteNote: null, allowStairsPreview: false, endpointsOpen: false });
      return;
    }
    set({
      selectedPoiId: id,
      recent: s.mode === 'search' ? recent : s.recent,
      mode: 'detail',
      returnMode: s.mode === 'category' ? 'category' : s.mode === 'detail' ? s.returnMode : 'home',
      detent: 'half',
      activeLevel: opts?.keepLevel ? s.activeLevel : poi.levelId,
      opsOpen: false,
    });
  },

  back() {
    const s = get();
    if (s.mapPick) return set({ mapPick: null, detent: 'half' });
    if (s.mode === 'nav') return s.endNav();
    if (s.mode === 'search' && s.pick) return set({ mode: 'route', pick: null, detent: 'half', query: '' });
    if (s.mode === 'route') {
      return s.selectedPoiId ? set({ mode: 'detail', detent: 'half', rerouteNote: null }) : s.goHome();
    }
    if (s.mode === 'detail' && s.returnMode === 'category' && s.category) {
      return set({ mode: 'category', detent: 'half', selectedPoiId: null });
    }
    s.goHome();
  },

  planRoute(to, from = 'here') {
    const s = get();
    const sel = to !== 'here' && to !== 'map' ? to : s.selectedPoiId;
    set({
      routeTo: to,
      routeFrom: from === to ? 'here' : from,
      selectedPoiId: sel,
      mode: 'route',
      detent: 'half',
      mapPick: null,
      stepIndex: 0,
      playing: false,
      rerouteNote: null,
      allowStairsPreview: false,
      opsOpen: false,
      endpointsOpen: false,
    });
  },
  setProfile: (profile) => set({ profile, rerouteNote: null, allowStairsPreview: false }),
  swapEndpoints() {
    const s = get();
    if (!s.routeTo) return;
    if (s.routeFrom === s.routeTo) {
      if (s.routeFrom !== 'map' || !s.fromMapPin || !s.toMapPin || s.fromMapPin.nodeId === s.toMapPin.nodeId) return;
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
  startNav: () => set({ mode: 'nav', detent: 'peek', stepIndex: 1, follow: true, playing: false }),
  endNav: () => set({ mode: 'route', detent: 'half', playing: false, stepIndex: 0, hereNodeId: get().station.hereNodeId }),
  setStep: (stepIndex) => set({ stepIndex, follow: true }),
  setPlaying: (playing) => set({ playing, follow: playing ? true : get().follow }),
  setFollow: (follow) => set({ follow }),

  rerouteAround(connectorId, fromNodeId) {
    const s = get();
    const node = s.station.graph.nodes.find((n) => n.id === fromNodeId);
    // With a position fix the journey restarts from "here"; without one it restarts from
    // the step the traveller said they are standing at, held as a pinned map point.
    const restart =
      !s.positionAvailable && node
        ? { fromMapPin: { nodeId: node.id, levelId: node.levelId, x: node.x, y: node.y, z: node.z }, routeFrom: 'map' as const }
        : { hereNodeId: fromNodeId, routeFrom: s.positionAvailable ? ('here' as const) : s.routeFrom };
    set({
      ...restart,
      blocked: s.blocked.includes(connectorId) ? s.blocked : [...s.blocked, connectorId],
      stepIndex: 1,
      playing: false,
      rerouteNote: { blockedId: connectorId },
      allowStairsPreview: false,
    });
  },

  toggleBlocked(id) {
    const s = get();
    const on = !s.blocked.includes(id);
    set({
      blocked: on ? [...s.blocked, id] : s.blocked.filter((b) => b !== id),
      rerouteNote: on ? { blockedId: id } : null,
      allowStairsPreview: false,
    });
  },
  resetDemo() {
    const s = get();
    set({ blocked: [], rerouteNote: null, reservations: {}, hereNodeId: s.station.hereNodeId, allowStairsPreview: false, positionAvailable: true });
  },
  toggleSaved(id) {
    const s = get();
    const on = !s.saved.includes(id);
    const saved = on ? [id, ...s.saved] : s.saved.filter((x) => x !== id);
    persist('saved', saved);
    set({ saved });
    return on;
  },
  restoreSaved(id, index) {
    const s = get();
    if (s.saved.includes(id)) return;
    const saved = [...s.saved];
    saved.splice(Math.max(0, Math.min(index, saved.length)), 0, id);
    persist('saved', saved);
    set({ saved });
  },
  renameSaved(id, name) {
    const trimmed = name.trim();
    set((s) => {
      const next = { ...s.savedNames };
      if (trimmed) next[id] = trimmed;
      else delete next[id];
      persist('savedNames', next);
      return { savedNames: next };
    });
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
  setStoreProfiles: (storeProfiles) =>
    set({
      storeProfiles: storeProfiles.map((p) => ({
        ...p,
        hero_image: resolveHeroImageUrl(p.hero_image),
      })),
    }),
  usePackage(station, content) {
    const hydratedStation = station.meta.source === 'knznav' ? hydrateStationLockers(station) : station;
    const fallbackProfiles = hydratedStation.meta.id === fixture.station.meta.id ? SYNTHETIC_STORE_PROFILES : [];
    const nextSceneVersion = get().sceneVersion + 1;
    set({
      station: hydratedStation,
      plan: null,
      packageContent: content,
      storeProfiles: fallbackProfiles,
      sceneVersion: nextSceneVersion,
      activeLevel: hydratedStation.defaultLevelId,
      hereNodeId: hydratedStation.hereNodeId,
      mode: 'home',
      detent: 'peek',
      selectedPoiId: null,
      routeTo: null,
      routeFrom: 'here',
      fromMapPin: null,
      toMapPin: null,
      allowStairsPreview: false,
      category: null,
      query: '',
      blocked: [],
      rerouteNote: null,
      loadingPackage: false,
      menuOpen: false,
    });
    if (typeof window !== 'undefined') {
      void fetchStoreSidecar(hydratedStation.meta.id).then((profiles) => {
        if (get().sceneVersion !== nextSceneVersion) return;
        if (profiles.length > 0) get().setStoreProfiles(profiles);
      });
      if (hydratedStation.meta.source === 'knznav') {
        void defaultLockerTelemetryProvider.fetchStationLockers(hydratedStation.meta.id).then((overrides) => {
          if (get().sceneVersion !== nextSceneVersion || overrides.size === 0) return;
          set((s) =>
            s.sceneVersion === nextSceneVersion ? { station: hydrateStationLockers(s.station, overrides) } : s,
          );
        });
      }
    }
  },
  useSynthetic() {
    cancelPackageLoads();
    set((s) => ({
      station: fixture.station,
      plan: fixture.plan,
      packageContent: null,
      storeProfiles: SYNTHETIC_STORE_PROFILES,
      sceneVersion: s.sceneVersion + 1,
      activeLevel: fixture.station.defaultLevelId,
      hereNodeId: fixture.station.hereNodeId,
      mode: 'home',
      detent: 'peek',
      selectedPoiId: null,
      routeTo: null,
      routeFrom: 'here',
      fromMapPin: null,
      toMapPin: null,
      allowStairsPreview: false,
      category: null,
      query: '',
      blocked: [],
      rerouteNote: null,
      loadingPackage: false,
    }));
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
  document.documentElement.lang = s.locale;
  document.documentElement.dataset.style = s.stylePreset;
}
