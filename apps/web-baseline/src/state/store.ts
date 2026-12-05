import { create } from 'zustand';
import { sakuramachiCentral } from '../data/sakuramachi.ts';
import type { StationPlan } from '../data/plan.ts';
import type { ChipKey } from '../domain/taxonomy.ts';
import type { Locale, PoiId, Station } from '../domain/types.ts';
import type { SceneContent } from '../scene/content.ts';
import type { ViewMode } from '../scene/engine.ts';

/** What the sheet (phone) or the side panel (desktop) is showing. */
export type SheetMode = 'home' | 'categories' | 'results' | 'detail' | 'route';
/** Full-surface pages that replace the map chrome entirely. */
export type Screen = 'settings' | 'myspots' | null;
export type Detent = 'peek' | 'half' | 'full';
export type SortKey = 'likes' | 'near';

export interface Filters {
  zone: 'paid' | 'unpaid' | null;
  early: boolean;
  /** Lockers only: has a bay that takes a suitcase. */
  large: boolean;
}
const NO_FILTERS: Filters = { zone: null, early: false, large: false };

/** What the result list is answering: a category chip, or a typed keyword. */
export type ResultsFor = { type: 'chip'; key: ChipKey } | { type: 'keyword'; q: string };

export type Dialog =
  | { kind: 'myspot-add'; poiId: PoiId }
  | { kind: 'myspot-rename'; poiId: PoiId }
  | { kind: 'myspot-limit' }
  | { kind: 'no-gps'; which?: 'from' | 'to' }
  | { kind: 'external'; title: string }
  | { kind: 'about' }
  | { kind: 'area' }
  | null;

export const MYSPOT_NAME_MAX = 40;
export const MYSPOT_LIMIT = 20;

const persisted = <T,>(key: string, fallback: T): T => {
  try {
    const raw = localStorage.getItem(`stanavi-baseline:${key}`);
    return raw ? (JSON.parse(raw) as T) : fallback;
  } catch {
    return fallback;
  }
};
const persist = (key: string, value: unknown) => {
  try {
    localStorage.setItem(`stanavi-baseline:${key}`, JSON.stringify(value));
  } catch {
    /* private mode: preferences simply do not persist */
  }
};

const fixture = sakuramachiCentral();
const urlParams = typeof location !== 'undefined' ? new URLSearchParams(location.search) : null;
const urlLang = urlParams?.get('lang') ?? null;

export interface MapPin {
  nodeId: number;
  levelId: string;
  x: number;
  y: number;
  z: number;
}

export type RouteEndpoint = 'here' | 'map' | PoiId;

let toastSeq = 0;

export interface AppState {
  locale: Locale;
  station: Station;
  /** Declarative plan for the synthetic station; null when a package supplies GLBs. */
  plan: StationPlan | null;
  packageContent: SceneContent | null;
  sceneVersion: number;
  loadingPackage: boolean;

  viewMode: ViewMode;
  explode: number;
  activeLevel: string;
  bearing: number;

  mode: SheetMode;
  detent: Detent;
  screen: Screen;
  /** The search field has focus: suggestions replace the sheet. */
  searching: boolean;
  /** When true and the query is empty, SearchPanel lists saved My Spots. */
  searchSaved: boolean;
  query: string;
  /** Non-null while search is choosing a route endpoint. */
  pick: 'from' | 'to' | null;
  resultsFor: ResultsFor | null;
  filters: Filters;
  sort: SortKey;
  selectedPoiId: PoiId | null;
  /** Detail was opened from a list, so it shows a back arrow instead of only a close. */
  detailFromList: boolean;
  /** Non-null while the user is tapping the map to pick a route endpoint. */
  mapPick: 'from' | 'to' | null;
  fromMapPin: MapPin | null;
  toMapPin: MapPin | null;

  routeFrom: RouteEndpoint;
  routeTo: RouteEndpoint | null;
  /** 段差なし (step-free): never a stair or an escalator. */
  stepFree: boolean;
  /** 屋内経路優先: stay under cover where a covered way exists. */
  indoor: boolean;
  /** Step the map is focused on, or null for the whole-route overview. */
  stepIndex: number | null;
  hereNodeId: number;
  /**
   * False when the device has no position fix (deep underground, permission denied).
   * Nothing may then claim a walking time "from here", and a route needs an explicit origin.
   */
  positionAvailable: boolean;

  blocked: string[];
  saved: PoiId[];
  savedNames: Record<PoiId, string>;
  liked: PoiId[];
  notifyDeals: boolean;
  notifyOnMap: boolean;
  dialog: Dialog;
  toast: { id: number; text: string } | null;
  /** Desktop only: the side panel is folded away and the map has the whole window. */
  panelCollapsed: boolean;

  setLocale(l: Locale): void;
  setViewMode(m: ViewMode): void;
  setExplode(k: number): void;
  setActiveLevel(id: string): void;
  setBearing(b: number): void;
  setDetent(d: Detent): void;
  setScreen(s: Screen): void;
  setPanelCollapsed(c: boolean): void;
  setPositionAvailable(v: boolean): void;
  setNotify(key: 'notifyDeals' | 'notifyOnMap', v: boolean): void;
  openDialog(d: Dialog): void;
  showToast(text: string): void;
  clearToast(id: number): void;

  goHome(): void;
  openCategories(): void;
  focusSearch(pick?: 'from' | 'to' | null, showSaved?: boolean): void;
  setSearchSaved(v: boolean): void;
  blurSearch(): void;
  setQuery(q: string): void;
  showResults(r: ResultsFor): void;
  setFilter<K extends keyof Filters>(k: K, v: Filters[K]): void;
  setSort(s: SortKey): void;
  selectPoi(id: PoiId): void;
  closeDetail(): void;
  back(): void;

  planRoute(to: RouteEndpoint, from?: RouteEndpoint): void;
  setEndpoint(which: 'from' | 'to', ep: RouteEndpoint): void;
  startMapPick(target: 'from' | 'to'): void;
  resolveMapPoint(pin: MapPin): void;
  swapEndpoints(): void;
  setStepFree(v: boolean): void;
  setIndoor(v: boolean): void;
  setStep(i: number | null): void;
  closeRoute(): void;

  toggleBlocked(id: string): void;
  resetDemo(): void;
  saveSpot(id: PoiId, name: string): void;
  removeSpot(id: PoiId): void;
  renameSpot(id: PoiId, name: string): void;
  toggleLike(id: PoiId): void;

  setLoadingPackage(v: boolean): void;
  usePackage(station: Station, content: SceneContent): void;
  useSynthetic(): void;
}

const routeReset = { stepIndex: null, mapPick: null, pick: null, searching: false, searchSaved: false, query: '' } as const;

export const useApp = create<AppState>((set, get) => ({
  locale: urlLang === 'en' || urlLang === 'ja' ? urlLang : persisted<Locale>('locale', 'ja'),
  station: fixture.station,
  plan: fixture.plan,
  packageContent: null,
  sceneVersion: 0,
  loadingPackage: false,

  viewMode: '2d',
  explode: 1.6,
  activeLevel: fixture.station.defaultLevelId,
  bearing: 0,

  mode: 'home',
  detent: 'peek',
  screen: null,
  searching: false,
  searchSaved: false,
  query: '',
  pick: null,
  resultsFor: null,
  filters: NO_FILTERS,
  sort: 'likes',
  selectedPoiId: null,
  detailFromList: false,
  mapPick: null,
  fromMapPin: null,
  toMapPin: null,

  routeFrom: 'here',
  routeTo: null,
  stepFree: false,
  indoor: false,
  stepIndex: null,
  hereNodeId: fixture.station.hereNodeId,
  positionAvailable: urlParams?.get('gps') !== 'off',

  blocked: [],
  saved: persisted<PoiId[]>('saved', []),
  savedNames: persisted<Record<PoiId, string>>('savedNames', {}),
  liked: persisted<PoiId[]>('liked', []),
  notifyDeals: true,
  notifyOnMap: true,
  dialog: null,
  toast: null,
  panelCollapsed: false,

  setLocale(locale) {
    persist('locale', locale);
    document.documentElement.lang = locale;
    set({ locale });
  },
  setViewMode: (viewMode) => set({ viewMode }),
  setExplode: (explode) => set({ explode }),
  setActiveLevel: (activeLevel) => set({ activeLevel }),
  setBearing: (bearing) => set({ bearing }),
  setDetent: (detent) => set({ detent }),
  setScreen: (screen) => set({ screen, searching: false, searchSaved: false }),
  setPanelCollapsed: (panelCollapsed) => set({ panelCollapsed }),
  setPositionAvailable: (positionAvailable) => set({ positionAvailable }),
  setNotify: (key, v) => set({ [key]: v } as Pick<AppState, typeof key>),
  openDialog: (dialog) => set({ dialog }),
  showToast: (text) => set({ toast: { id: ++toastSeq, text } }),
  clearToast: (id) => set((s) => (s.toast?.id === id ? { toast: null } : s)),

  goHome: () =>
    set({ mode: 'home', detent: 'peek', searching: false, searchSaved: false, query: '', pick: null, resultsFor: null, selectedPoiId: null, detailFromList: false, mapPick: null, filters: NO_FILTERS, stepIndex: null }),
  openCategories: () => set({ mode: 'categories', detent: 'half', searching: false, searchSaved: false, query: '', pick: null, selectedPoiId: null, panelCollapsed: false }),
  focusSearch: (pick = null, showSaved = false) =>
    set((s) => ({ searching: true, pick, searchSaved: showSaved, query: pick ? '' : s.query, mapPick: null, panelCollapsed: false })),
  setSearchSaved: (searchSaved) => set({ searchSaved }),
  blurSearch: () => set((s) => ({ searching: false, searchSaved: false, pick: null, query: s.mode === 'home' || s.mode === 'categories' ? '' : s.query })),
  setQuery: (query) => set({ query }),
  showResults: (resultsFor) =>
    set({
      mode: 'results',
      resultsFor,
      detent: 'half',
      searching: false,
      searchSaved: false,
      pick: null,
      query: resultsFor.type === 'keyword' ? resultsFor.q : '',
      selectedPoiId: null,
      detailFromList: false,
      filters: NO_FILTERS,
      sort: 'likes',
      screen: null,
      panelCollapsed: false,
    }),
  setFilter: (k, v) => set((s) => ({ filters: { ...s.filters, [k]: v } })),
  setSort: (sort) => set({ sort }),

  selectPoi(id) {
    const s = get();
    const poi = s.station.pois.find((p) => p.id === id);
    if (!poi) return;
    // Choosing a place while an endpoint is being picked resolves straight into the planner.
    const target = s.mapPick ?? s.pick;
    if (target) return s.setEndpoint(target, id);
    set({
      selectedPoiId: id,
      mode: 'detail',
      detailFromList: s.mode === 'results' || (s.mode === 'detail' && s.detailFromList),
      detent: 'half',
      searching: false,
      searchSaved: false,
      screen: null,
      activeLevel: poi.levelId,
      panelCollapsed: false,
    });
  },
  closeDetail() {
    const s = get();
    if (s.resultsFor && s.detailFromList) set({ mode: 'results', selectedPoiId: null, detent: 'half' });
    else s.goHome();
  },

  back() {
    const s = get();
    if (s.dialog) return set({ dialog: null });
    if (s.screen) return set({ screen: null });
    if (s.searching) return s.blurSearch();
    if (s.mapPick) return set({ mapPick: null, detent: 'half' });
    if (s.mode === 'route') return s.closeRoute();
    if (s.mode === 'detail') return s.closeDetail();
    s.goHome();
  },

  planRoute(to, from = 'here') {
    const s = get();
    const nextFrom = from === to ? 'here' : from;
    set({
      ...routeReset,
      routeTo: to,
      routeFrom: nextFrom,
      fromMapPin: nextFrom === 'map' ? s.fromMapPin : null,
      toMapPin: to === 'map' ? s.toMapPin : null,
      selectedPoiId: to !== 'here' && to !== 'map' ? to : s.selectedPoiId,
      mode: 'route',
      detent: 'peek',
      screen: null,
      panelCollapsed: false,
    });
  },
  setEndpoint(which, ep) {
    const s = get();
    const other = which === 'from' ? s.routeTo : s.routeFrom;
    // Picking the place already at the other end swaps the two instead of routing a place to itself.
    const samePlace = ep !== 'map' && other === ep;
    const next =
      which === 'from'
        ? samePlace
          ? { routeFrom: ep, routeTo: s.routeFrom, fromMapPin: null, toMapPin: s.routeFrom === 'map' ? s.fromMapPin : null }
          : { routeFrom: ep, routeTo: s.routeTo, fromMapPin: ep === 'map' ? s.fromMapPin : null, toMapPin: s.toMapPin }
        : samePlace
          ? { routeTo: ep, routeFrom: s.routeTo ?? 'here', toMapPin: null, fromMapPin: s.routeTo === 'map' ? s.toMapPin : null }
          : { routeTo: ep, routeFrom: s.routeFrom, toMapPin: ep === 'map' ? s.toMapPin : null, fromMapPin: s.fromMapPin };
    set({ ...routeReset, ...next, mode: 'route', detent: 'peek' });
  },
  startMapPick: (target) => set({ ...routeReset, mapPick: target, mode: 'route', detent: 'peek' }),
  resolveMapPoint(pin) {
    const target = get().mapPick;
    if (!target) return;
    set({
      ...routeReset,
      ...(target === 'from' ? { routeFrom: 'map' as const, fromMapPin: pin } : { routeTo: 'map' as const, toMapPin: pin }),
      mode: 'route',
      detent: 'peek',
    });
  },
  swapEndpoints() {
    const s = get();
    if (!s.routeTo) return;
    if (s.routeFrom === s.routeTo && s.routeFrom !== 'map') return;
    set({ routeFrom: s.routeTo, routeTo: s.routeFrom, fromMapPin: s.toMapPin, toMapPin: s.fromMapPin, stepIndex: null });
  },
  setStepFree: (stepFree) => set({ stepFree, stepIndex: null }),
  setIndoor: (indoor) => set({ indoor, stepIndex: null }),
  setStep: (stepIndex) => set({ stepIndex }),
  closeRoute() {
    const s = get();
    const dest = s.routeTo && s.routeTo !== 'here' && s.routeTo !== 'map' ? s.routeTo : null;
    set({ ...routeReset, routeTo: null, routeFrom: 'here', fromMapPin: null, toMapPin: null });
    if (dest && s.station.pois.some((p) => p.id === dest)) set({ mode: 'detail', selectedPoiId: dest, detent: 'half' });
    else get().goHome();
  },

  toggleBlocked(id) {
    const s = get();
    const on = !s.blocked.includes(id);
    set({ blocked: on ? [...s.blocked, id] : s.blocked.filter((b) => b !== id), stepIndex: null });
  },
  resetDemo() {
    const s = get();
    set({ blocked: [], hereNodeId: s.station.hereNodeId, positionAvailable: true, stepFree: false, indoor: false, stepIndex: null });
  },
  saveSpot(id, name) {
    const s = get();
    const saved = s.saved.includes(id) ? s.saved : [id, ...s.saved];
    const savedNames = { ...s.savedNames, [id]: name.trim().slice(0, MYSPOT_NAME_MAX) };
    persist('saved', saved);
    persist('savedNames', savedNames);
    set({ saved, savedNames });
  },
  removeSpot(id) {
    const s = get();
    const saved = s.saved.filter((x) => x !== id);
    const savedNames = { ...s.savedNames };
    delete savedNames[id];
    persist('saved', saved);
    persist('savedNames', savedNames);
    set({ saved, savedNames });
  },
  renameSpot(id, name) {
    const s = get();
    const savedNames = { ...s.savedNames, [id]: name.trim().slice(0, MYSPOT_NAME_MAX) };
    persist('savedNames', savedNames);
    set({ savedNames });
  },
  toggleLike(id) {
    const s = get();
    const liked = s.liked.includes(id) ? s.liked.filter((x) => x !== id) : [...s.liked, id];
    persist('liked', liked);
    set({ liked });
  },

  setLoadingPackage: (loadingPackage) => set({ loadingPackage }),
  usePackage(station, content) {
    set((s) => ({
      station,
      plan: null,
      packageContent: content,
      sceneVersion: s.sceneVersion + 1,
      activeLevel: station.defaultLevelId,
      hereNodeId: station.hereNodeId,
      mode: 'home',
      detent: 'peek',
      screen: null,
      searching: false,
      searchSaved: false,
      query: '',
      resultsFor: null,
      selectedPoiId: null,
      routeTo: null,
      routeFrom: 'here',
      fromMapPin: null,
      toMapPin: null,
      mapPick: null,
      stepIndex: null,
      blocked: [],
      loadingPackage: false,
    }));
  },
  useSynthetic() {
    set((s) => ({
      station: fixture.station,
      plan: fixture.plan,
      packageContent: null,
      sceneVersion: s.sceneVersion + 1,
      activeLevel: fixture.station.defaultLevelId,
      hereNodeId: fixture.station.hereNodeId,
      mode: 'home',
      detent: 'peek',
      screen: null,
      searching: false,
      searchSaved: false,
      query: '',
      resultsFor: null,
      selectedPoiId: null,
      routeTo: null,
      routeFrom: 'here',
      fromMapPin: null,
      toMapPin: null,
      mapPick: null,
      stepIndex: null,
      blocked: [],
    }));
  },
}));

if (typeof document !== 'undefined') document.documentElement.lang = useApp.getState().locale;
