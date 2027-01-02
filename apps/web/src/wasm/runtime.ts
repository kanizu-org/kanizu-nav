import {
  attachFresh,
  backendOrder,
  loadModule,
  DEGRADE,
  FrameReader,
  initialised,
  LABEL_DEGRADE_MASK,
  LABEL_DEGRADE_SHIFT,
  LABEL_FLOOR_TAG,
  LABEL_LEAVING,
  LABEL_MARKER,
  LABEL_ROUTE_FLOOR,
  LABEL_SELECTED,
  LABEL_SIDE_MASK,
  LABEL_SIDE_SHIFT,
  LABEL_TIER_MASK,
  LOAD_STAGE,
  MARKER,
  openMapWithFallback,
  openPackage,
  PACING,
  PIP_ACTIVE,
  PIP_CACHED_HIT,
  PIP_ELEVATOR,
  PIP_NONE,
  PIP_READY,
  SIDE,
  SURFACE,
  type FrameOut,
  type KnzMap,
  type KnzPackage,
  type KnzSession,
  type KnzWasmGlue,
  type LoadedWasmModule,
  type OpenMapTimings,
  type WasmBackend,
  type WasmModules,
} from '../../../../crates/knz-ffi/web/knz-web.js';

export {
  DEGRADE,
  LABEL_DEGRADE_MASK,
  LABEL_DEGRADE_SHIFT,
  LABEL_FLOOR_TAG,
  LABEL_LEAVING,
  LABEL_MARKER,
  LABEL_ROUTE_FLOOR,
  LABEL_SELECTED,
  LABEL_SIDE_MASK,
  LABEL_SIDE_SHIFT,
  LABEL_TIER_MASK,
  MARKER,
  PIP_ACTIVE,
  PIP_CACHED_HIT,
  PIP_ELEVATOR,
  PIP_NONE,
  PIP_READY,
  SIDE,
};

/** Walk from the traveller to one POI, as Rust measured it. */
export interface WalkInfo {
  /** Real walking seconds × WALK_SPEED_MPS — the app's "cost metres" convention, same as route previews. */
  costM: number;
  /** Real walked metres. */
  walkM: number;
  seconds: number;
  zone: RustZoneRelation;
  viaGate: L10n | null;
  outOfService: boolean;
  /** Same zone, or a place travellers cross gates for: ranks ahead of in-zone amenities behind a gate. */
  rankClass: 0 | 1 | 2;
}

/** Categories travellers cross fare gates for by nature; "nearest" ranks them by time alone. */
const GATE_BOUNDARY = new Set(['platform', 'exit', 'gate', 'ticketing', 'bus', 'taxi']);

/** `rank_by_walking` for the active route profile, so row times match the route preview. */
export function walkRank(fromNodeId: number, profile: RouteProfile = 'fastest') {
  return {
    from: { node_id: fromNodeId },
    profile: profile === 'stepfree' ? 'step_free' : 'fastest',
    prefer_indoor: profile === 'indoor',
  };
}
import { WALK_SPEED_MPS, type L10n, type Lang, type RouteProfile, type Station } from '../domain/types.ts';
import type { GuidedRoute } from '../domain/guidance.ts';
import { clock } from '../lib/clock.ts';
import { WorldMap, type WorldAssets, type WorldHost } from './world.ts';
import type { ContentSummary } from '../data/placeContent.ts';
import type { CutawayMode } from '../state/floorRail.ts';
import {
  adaptRustGuidance,
  adaptRustRoute,
  adaptSearchHits,
  buildStationFromPackage,
  kanaFallbackCategory,
  type AdaptedSearchHit,
} from './stationAdapter.ts';
import {
  REST_AZIMUTH_3D,
  type LocationInput,
  type PkgInfo,
  type PkgPoi,
  type QuickPickItem,
  type RustCategoriesResponse,
  type RustEmptyRecovery,
  type RustGuidedRoute,
  type RustNearestResponse,
  type RustZoneRelation,
  type RustLabelCatalogEntry,
  type RustMapView,
  type RustMarkerInput,
  type RustNavMode,
  type RustNavGuidanceResponse,
  type RustNavResponse,
  type RustPickHit,
  type RustPipParams,
  type RustPipResponse,
  type RustPositionResponse,
  type RustRouteFloor,
  type RustRouteOutcome,
  type RustRouteSyncReply,
  type RustSearchResponse,
  type RustVoiceMode,
  type ViewMode,
} from './types.ts';

export interface LabelAnchorRecord {
  labelId: number;
  x: number;
  y: number;
  tier: number;
  flags: number;
  depth: number;
}

export interface FrameSnapshot {
  frameOut: FrameOut;
  labels: readonly LabelAnchorRecord[];
  labelCount: number;
  catalog: readonly RustLabelCatalogEntry[];
  levelIdsByFloor: readonly string[];
}

export interface Padding {
  top: number;
  right: number;
  bottom: number;
  left: number;
}

export interface ObstacleRect {
  x: number;
  y: number;
  w: number;
  h: number;
}

type FrameListener = (snap: FrameSnapshot) => void;
type BearingListener = (azimuthRad: number) => void;

function wasmAssetUrl(rel: string): string {
  const base =
    typeof location !== 'undefined'
      ? new URL((import.meta.env?.BASE_URL as string | undefined) || '/', location.href)
      : new URL('http://localhost/');
  return new URL(`wasm/${rel}`, base).href;
}

function createWasmModules(): WasmModules {
  return {
    webgpu: async () => initialised((await import(/* @vite-ignore */ wasmAssetUrl('pkg-webgpu/knz_ffi.js'))) as KnzWasmGlue),
    webgl2: async () => initialised((await import(/* @vite-ignore */ wasmAssetUrl('pkg-webgl2/knz_ffi.js'))) as KnzWasmGlue),
  };
}

function queryBackendOverride(): WasmBackend | undefined {
  if (typeof location === 'undefined') return undefined;
  const raw = new URLSearchParams(location.search).get('backend');
  return raw === 'webgpu' || raw === 'webgl2' ? raw : undefined;
}

/**
 * Detects iOS / iPadOS Safari or low-RAM devices (`deviceMemory <= 4 GiB`)
 * where simultaneously resident 3D floor meshes should be capped at 2.
 */
function isLowRamWebDevice(): boolean {
  if (typeof navigator === 'undefined') return false;
  const nav = navigator as Navigator & { deviceMemory?: number };
  if (typeof nav.deviceMemory === 'number' && nav.deviceMemory <= 4) {
    return true;
  }
  const ua = nav.userAgent || '';
  if (/iPhone|iPad|iPod/i.test(ua)) return true;
  if (nav.platform === 'MacIntel' && (nav.maxTouchPoints ?? 0) > 1) return true;
  return false;
}

export interface OpenedStationResult {
  station: Station;
  backend: WasmBackend;
  tried: { backend: WasmBackend; error: string }[];
  timings: OpenMapTimings;
}

export interface MapStopError {
  kind: 'build' | 'gpu';
  detail: string;
}

export interface KnzWebRuntimeOptions {
  modules?: WasmModules;
  recoveryRetryDelayMs?: number;
}

/**
 * Owns the active Rust wasm `KnzPackage` + `KnzSession` + `KnzMap`, the split backend loader,
 * runtime WebGPU→WebGL2 sticky fallback, the pacing-driven rAF render loop, and surface recovery.
 */
export class KnzWebRuntime {
  private modules: WasmModules | null = null;
  private readonly recoveryRetryDelayMs: number;
  /** Remembered backend when WebGPU fails at runtime so later opens never pay a double open. */
  private stickyBackend: WasmBackend | undefined = queryBackendOverride();

  private container: HTMLDivElement | null = null;
  private canvas: HTMLCanvasElement | null = null;
  private pkg: KnzPackage | null = null;
  private session: KnzSession | null = null;
  world: WorldMap | null = null;
  private map: KnzMap | null = null;
  private module: LoadedWasmModule | null = null;
  private reader: FrameReader | null = null;
  private backend: WasmBackend | null = null;
  private gpuDesc: string | null = null;
  private tried: { backend: WasmBackend; error: string }[] = [];
  private timings: OpenMapTimings | null = null;

  private catalog: RustLabelCatalogEntry[] = [];
  private levelIdsByIndex: string[] = [];
  private levelIdsByFloor: string[] = [];
  private levelAlias: Record<string, string> = {};
  private currentBlob: Blob | null = null;
  private currentSource: 'knznav' | 'synthetic' = 'synthetic';
  private syntheticBlobPromise: Promise<Blob> | null = null;
  private view: RustMapView | null = null;
  private viewDirty = false;
  private viewMode: ViewMode = '2d';
  private lastAzimuthRad = Number.NaN;
  private lastLoadProgressKey = '';
  private loadNoProgressTicks = 0;
  private buildFailed = false;
  private mapError: MapStopError | null = null;

  private padding: Padding = { top: 64, right: 68, bottom: 180, left: 0 };
  private lastViewportKey = '';
  private lastObstaclesKey = '';
  private lastPipKey = '';
  private lastPipResponse: RustPipResponse | null = null;
  private lastResultSetKey = '';
  private lastMarkersKey = '';
  private reducedMotion = false;
  private themeScheme: 'light' | 'dark' = 'light';
  private suspended = false;
  private recovering = false;
  private activeRecoveryReason: string | null = null;
  private pendingRecoveryReason: string | null = null;
  private recoveryRetryTimerId: ReturnType<typeof setTimeout> | null = null;
  private cancelRecoveryWait: (() => void) | null = null;
  private recoveryCount = 0;

  private rafId = 0;
  private slowTimerId: ReturnType<typeof setTimeout> | null = null;
  private running = false;
  private lastTime = 0;
  private openSeq = 0;
  private routeEpoch = 0;
  private routeSyncListener: ((method: string, reply: RustRouteSyncReply) => void) | null = null;
  /** The user blocks this session has been given; a session opens with none. */
  private userBlocks: { session: KnzSession; ids: Set<string> } | null = null;
  private lastRouteFramed: boolean | null = null;
  private activeOpenController: AbortController | null = null;

  /** Pre-allocated label anchor buffer to avoid per-frame allocations. */
  private labelPool: LabelAnchorRecord[] = [];
  private lastFrameOut: FrameOut | null = null;
  private lastLabelCount = 0;

  private frameListeners = new Set<FrameListener>();
  private mapErrorListeners = new Set<(err: MapStopError | null) => void>();
  private bearingListener: BearingListener | null = null;

  constructor(opts: KnzWebRuntimeOptions = {}) {
    this.modules = opts.modules ?? null;
    this.recoveryRetryDelayMs = opts.recoveryRetryDelayMs ?? 1000;
  }

  private getModules(): WasmModules {
    if (!this.modules) this.modules = createWasmModules();
    return this.modules;
  }

  public getMapError(): MapStopError | null {
    return this.mapError;
  }

  public subscribeMapError(fn: (err: MapStopError | null) => void): () => void {
    this.mapErrorListeners.add(fn);
    return () => {
      this.mapErrorListeners.delete(fn);
    };
  }

  private setMapError(err: MapStopError | null): void {
    if (this.mapError?.kind === err?.kind && this.mapError?.detail === err?.detail) return;
    this.mapError = err;
    for (const listener of this.mapErrorListeners) {
      listener(err);
    }
  }

  public getBackend(): WasmBackend | null {
    return this.backend;
  }

  public getStickyBackend(): WasmBackend | undefined {
    return this.stickyBackend;
  }

  public getView(): RustMapView | null {
    if (this.viewDirty && this.map) {
      this.syncViewFromDescribe();
    }
    return this.view;
  }

  public getCatalog(): readonly RustLabelCatalogEntry[] {
    return this.catalog;
  }

  public getCurrentBlob(): Blob | null {
    return this.currentBlob;
  }

  public hasSession(): boolean {
    return this.session !== null && this.map !== null;
  }

  public hasMountedStation(): boolean {
    return this.hasSession() && (!this.world || !!this.world.state.station_id);
  }

  /** Restore only the map side of the existing package/session bridge. No
   * new session, route epoch, navigation start or station-store replacement. */
  public remountWalk(epoch: number) {
    if (!this.map || !this.pkg || !this.session) throw new Error('No walking session to restore');
    if (this.map.mountRequested(this.pkg, this.session, epoch) === undefined) return;
    this.lastPipKey = this.lastMarkersKey = this.lastResultSetKey = '';
    this.lastPipResponse = null;
    this.lastLoadProgressKey = '';
    this.loadNoProgressTicks = 0;
    this.syncViewFromDescribe();
  }

  public getRouteEpoch(): number {
    return this.routeEpoch;
  }

  public getCanvasContainer(): HTMLDivElement | null {
    return this.container;
  }

  public setBearingListener(fn: BearingListener | null): void {
    this.bearingListener = fn;
  }

  public subscribeFrame(fn: FrameListener): () => void {
    this.frameListeners.add(fn);
    if (this.lastFrameOut) {
      fn(this.currentSnapshot());
    }
    return () => {
      this.frameListeners.delete(fn);
    };
  }

  private currentSnapshot(): FrameSnapshot {
    return {
      frameOut: this.lastFrameOut!,
      labels: this.labelPool,
      labelCount: this.lastLabelCount,
      catalog: this.catalog,
      levelIdsByFloor: this.levelIdsByFloor,
    };
  }

  public attachContainer(el: HTMLDivElement): void {
    this.container = el;
    if (this.canvas && this.canvas.parentElement !== el) {
      el.appendChild(this.canvas);
    }
    this.applyViewport();
  }

  public detachContainer(el: HTMLDivElement): void {
    if (this.container !== el) return;
    this.container = null;
    this.stopLoop();
  }

  public viewportMetrics(): { w: number; h: number; dpr: number } {
    const maxDpr = this.viewMode === '3d' ? 2 : 3;
    const dpr = Math.min(maxDpr, Math.max(1, (typeof window !== 'undefined' ? window.devicePixelRatio : 1) || 1));
    const cw = this.container?.clientWidth || (typeof window !== 'undefined' ? window.innerWidth : 390);
    const ch = this.container?.clientHeight || (typeof window !== 'undefined' ? window.innerHeight : 844);
    return {
      w: Math.max(1, Math.round(cw * dpr)),
      h: Math.max(1, Math.round(ch * dpr)),
      dpr,
    };
  }

  public setPadding(top: number, bottom: number, left: number, right: number): void {
    const next = {
      top: Math.max(0, Math.round(top)),
      right: Math.max(0, Math.round(right)),
      bottom: Math.max(0, Math.round(bottom)),
      left: Math.max(0, Math.round(left)),
    };
    if (
      next.top === this.padding.top &&
      next.right === this.padding.right &&
      next.bottom === this.padding.bottom &&
      next.left === this.padding.left
    ) {
      return;
    }
    this.padding = next;
    this.applyViewport();
  }

  public applyViewport(force = false): void {
    if (!this.map) return;
    const { w, h, dpr } = this.viewportMetrics();
    const { top, right, bottom, left } = this.padding;
    const key = `${w}x${h}@${dpr}:${top},${right},${bottom},${left}`;
    if (!force && key === this.lastViewportKey) return;
    this.lastViewportKey = key;
    if (this.canvas) {
      if (this.canvas.width !== w) this.canvas.width = w;
      if (this.canvas.height !== h) this.canvas.height = h;
    }
    try {
      this.map.setViewport(w, h, dpr, top, right, bottom, left);
      this.wake();
    } catch (err) {
      console.error('[knz-web] setViewport failed:', err);
    }
  }

  public setObstacles(rects: ObstacleRect[]): void {
    if (!this.map) return;
    const clamped = rects.slice(0, 8).map((r) => ({
      x: Math.round(r.x),
      y: Math.round(r.y),
      w: Math.max(0, Math.round(r.w)),
      h: Math.max(0, Math.round(r.h)),
    }));
    const key = JSON.stringify(clamped);
    if (key === this.lastObstaclesKey) return;
    this.lastObstaclesKey = key;
    this.mapCall('map.set_obstacles', { rects: clamped });
  }

  public setPip(params: RustPipParams): RustPipResponse | null {
    if (!this.hasMountedStation()) return null;
    const payload: Record<string, unknown> = params.enabled && params.rect_pt
      ? {
          enabled: true,
          rect_pt: params.rect_pt.map((v) => Math.round(v * 10) / 10),
          corner_radius_pt: Math.round((params.corner_radius_pt ?? 14) * 10) / 10,
          expanded: Boolean(params.expanded),
          ...(typeof params.transition_index === 'number' ? { transition_index: params.transition_index } : {}),
        }
      : { enabled: false };
    const key = JSON.stringify(payload);
    if (key === this.lastPipKey) return this.lastPipResponse;
    this.lastPipKey = key;
    this.lastPipResponse = this.mapCall<RustPipResponse>('map.set_pip', payload);
    this.wake();
    return this.lastPipResponse;
  }

  public setReducedMotion(reduced: boolean): void {
    this.reducedMotion = reduced;
    if (this.map) {
      this.mapCall('map.set_reduced_motion', { reduced });
    }
  }

  public setTheme(scheme: 'light' | 'dark'): void {
    this.themeScheme = scheme;
    if (this.map) {
      this.mapCall('map.set_theme', { scheme });
    }
  }

  public setSuspended(suspended: boolean): void {
    this.suspended = suspended;
    if (!this.map) return;
    this.map.setSuspended(suspended);
    if (suspended) this.stopLoop();
    else this.wake();
  }

  private isTabHidden(): boolean {
    return this.suspended || (typeof document !== 'undefined' && document.hidden);
  }

  private abortRecoveryWait(): void {
    if (this.recoveryRetryTimerId !== null) {
      clearTimeout(this.recoveryRetryTimerId);
      this.recoveryRetryTimerId = null;
    }
    const cancel = this.cancelRecoveryWait;
    this.cancelRecoveryWait = null;
    cancel?.();
  }

  private waitForRecoveryRetry(): Promise<boolean> {
    this.abortRecoveryWait();
    return new Promise<boolean>((resolve) => {
      let settled = false;
      const finish = (proceed: boolean) => {
        if (settled) return;
        settled = true;
        if (this.recoveryRetryTimerId !== null) {
          clearTimeout(this.recoveryRetryTimerId);
          this.recoveryRetryTimerId = null;
        }
        this.cancelRecoveryWait = null;
        resolve(proceed);
      };
      this.cancelRecoveryWait = () => finish(false);
      this.recoveryRetryTimerId = setTimeout(() => finish(true), this.recoveryRetryDelayMs);
    });
  }

  /**
   * Handles browser `document.visibilitychange` (hidden-tab recovery):
   * pauses the render loop while hidden, and triggers clean `recover()` on resume
   * if WebGL context loss, WebGPU device loss, or `SURFACE.LOST` occurred while hidden.
   */
  public handleVisibilityChange(hidden: boolean): void {
    if (hidden) {
      if (this.recovering && this.activeRecoveryReason) {
        this.pendingRecoveryReason = this.activeRecoveryReason;
        this.abortRecoveryWait();
      }
      this.setSuspended(true);
      return;
    }
    this.suspended = false;
    if (!this.map) return;
    this.map.setSuspended(false);
    const reason = this.pendingRecoveryReason ?? this.detectHiddenContextLoss();
    if (reason) {
      if (this.recovering) {
        this.pendingRecoveryReason = reason;
        return;
      }
      this.pendingRecoveryReason = null;
      void this.recover(reason);
      return;
    }
    this.wake();
  }

  private detectHiddenContextLoss(): string | null {
    if (this.lastFrameOut?.surfaceStatus === SURFACE.LOST) {
      return 'GPU surface lost while hidden';
    }
    if (this.backend === 'webgl2' && this.canvas) {
      try {
        const gl = this.canvas.getContext('webgl2');
        if (gl && gl.isContextLost()) {
          return 'WebGL context lost while hidden';
        }
      } catch {
        /* ignore canvas context probe failures */
      }
    }
    return null;
  }

  /** Queues recovery while hidden, or recovers immediately when visible. */
  private scheduleOrRecover(why: string, canvas: HTMLCanvasElement | null = this.canvas): void {
    if (!this.map) return;
    if (canvas && canvas !== this.canvas) return;
    if (this.isTabHidden()) {
      this.pendingRecoveryReason = why;
      this.stopLoop();
      return;
    }
    void this.recover(why, canvas);
  }

  private makeCanvas = (): HTMLCanvasElement => {
    const canvas = document.createElement('canvas');
    const { w, h } = this.viewportMetrics();
    canvas.width = w;
    canvas.height = h;
    canvas.className = 'sn-canvas__surface';
    canvas.style.width = '100%';
    canvas.style.height = '100%';
    canvas.style.display = 'block';
    canvas.addEventListener('webglcontextlost', (e) => {
      if (canvas !== this.canvas || !this.map) return;
      e.preventDefault();
      this.scheduleOrRecover('WebGL context lost', canvas);
    });
    canvas.addEventListener('webglcontextrestored', () => {
      if (canvas !== this.canvas || !this.map) return;
      this.scheduleOrRecover('WebGL context restored', canvas);
    });
    return canvas;
  };

  private configureMap(map: KnzMap) {
    if (isLowRamWebDevice()) map.setMaxResident3dFloors(2);
    map.call('map.set_reduced_motion', JSON.stringify({ reduced: this.reducedMotion }));
    map.call('map.set_theme', JSON.stringify({ scheme: this.themeScheme }));
    map.onGpuLost(() => {
      if (this.map === map) this.scheduleOrRecover('WebGPU device lost');
    });
    const { w, h, dpr } = this.viewportMetrics();
    const { top, right, bottom, left } = this.padding;
    map.setViewport(w, h, dpr, top, right, bottom, left);
  }

  /** Attach a world with no station. Even without a working surface, the CPU
   * scene can still advance flights and open stations from the flat list. */
  public async startWorld(assets: WorldAssets, host: WorldHost, deferPresent = false) {
    const seq = ++this.openSeq;
    const order = await backendOrder({ only: this.stickyBackend });
    for (const backend of order) {
      let world: WorldMap | undefined;
      try {
        const module = await loadModule(this.getModules(), backend);
        if (seq !== this.openSeq) return;
        world = new WorldMap(module.glue, assets, host, this);
        const map = world.map;
        this.configureMap(map);
        let canvas: HTMLCanvasElement | null = null;
        try {
          const result = await attachFresh(map, backend, this.makeCanvas);
          if (!result.cancelled) canvas = result.canvas;
        } catch (error) {
          if (backend !== order.at(-1)) throw error;
        }
        world.flat = !canvas;
        if (seq !== this.openSeq) {
          canvas?.remove();
          world.dispose();
          return;
        }
        if (backend === 'webgl2' && this.tried.length) this.stickyBackend = backend;
        this.world = world;
        this.map = map;
        this.module = module;
        this.backend = backend;
        this.canvas = canvas;
        this.reader = new FrameReader(module.memory, map);
        this.gpuDesc = map.gpuDescription() ?? null;
        this.setMapError(null);
        if (canvas && this.container) this.mountCanvasInternal(canvas);
        world.startTransit(module.glue);
        if (!deferPresent) this.presentWorld();
        return;
      } catch (error) {
        world?.dispose();
        this.tried.push({ backend, error: String(error) });
        if (backend === order.at(-1)) throw error;
      }
    }
  }

  private presentWorld() {
    this.applyViewport(true);
    this.renderOnce(0);
    this.publishDebugHandle();
    this.wake();
  }

  /** Backends live in different WASM memories. Rebuild the world before
   * reopening its station, then replay an interrupted flight, not its epoch. */
  private async fallbackToWebGL() {
    // Do not discard the CPU scene if the fallback module itself is missing.
    const losingMap = this.map;
    await loadModule(this.getModules(), 'webgl2');
    if (this.map !== losingMap) return;
    const world = this.world;
    const ride = world?.transit?.save();
    const blob = this.currentBlob;
    const view = this.getView();
    this.dispose();
    this.stickyBackend = 'webgl2';
    if (world) await this.startWorld(world.assets, world.host, true);
    const opened = blob && await this.openBlob(blob, {
      source: this.currentSource, initialViewMode: this.viewMode, positionAvailable: false, deferMount: !!world,
    });
    if (opened && view?.level_id) this.setFloor(view.level_id);
    if (world && this.world) {
      this.world.restore(world, opened?.station ?? null);
      this.presentWorld();
      if (ride) await this.world.transit?.restore(ride);
    }
    this.recoveryCount++;
  }

  /**
   * Same-backend recovery preserves the Rust CPU scene and session. On attach,
   * Rust rebuilds the pipelines before restarting any station uploads. Retry
   * once, then fall back to WebGL2 or the accessible CPU-only world.
   */
  public async recover(why = 'Manual recovery', canvas: HTMLCanvasElement | null = this.canvas): Promise<void> {
    if (this.recovering || !this.map || !this.backend) return;
    if (canvas && canvas !== this.canvas) return;
    if (this.isTabHidden()) {
      this.pendingRecoveryReason = why;
      this.stopLoop();
      return;
    }
    const targetMap = this.map;
    const lostCanvas = canvas;
    const targetBackend = this.backend;
    this.recovering = true;
    this.activeRecoveryReason = why;
    this.pendingRecoveryReason = null;
    this.stopLoop();
    console.warn(`[knz-web] ${why}; recovering on ${targetBackend}`);
    try {
      for (let attempt = 1; attempt <= 2; attempt++) {
        try {
          targetMap.resetGpu();
          if (attempt === 1) {
            lostCanvas?.remove();
            if (this.canvas === lostCanvas) this.canvas = null;
          }
          const result = await attachFresh(targetMap, targetBackend, this.makeCanvas);
          if (result.cancelled) return;
          if (this.map !== targetMap) {
            result.canvas.remove();
            return;
          }
          this.canvas = result.canvas;
          this.recoveryCount++;
          this.buildFailed = false;
          this.setMapError(null);
          if (this.container && result.canvas.parentElement !== this.container) {
            this.mountCanvasInternal(result.canvas);
          }
          this.gpuDesc = targetMap.gpuDescription() ?? null;
          this.lastLoadProgressKey = '';
          this.loadNoProgressTicks = 0;
          this.applyViewport(true);
          if (this.isTabHidden()) {
            targetMap.setSuspended(true);
            return;
          }
          this.renderOnce(0);
          this.publishDebugHandle();
          this.wake();
          return;
        } catch (err) {
          console.error(`[knz-web] GPU recovery failed (attempt ${attempt}/2):`, err);
          if (this.map !== targetMap) return;
          if (this.isTabHidden()) {
            this.pendingRecoveryReason = why;
            return;
          }
          if (attempt === 1) {
            const proceed = await this.waitForRecoveryRetry();
            if (!proceed || this.map !== targetMap) return;
            if (this.isTabHidden()) {
              this.pendingRecoveryReason = why;
              return;
            }
            continue;
          }
          if (targetBackend === 'webgpu') {
            try {
              await this.fallbackToWebGL();
              return;
            } catch (fallbackError) {
              err = fallbackError;
            }
          }
          if (this.world) {
            this.world.flat = true;
            this.world.host.state(this.world.state, true);
            return;
          }
          this.stopLoop();
          this.setMapError({ kind: 'gpu', detail: err instanceof Error ? err.message : String(err) });
          return;
        }
      }
    } finally {
      this.abortRecoveryWait();
      this.activeRecoveryReason = null;
      this.recovering = false;
      if (this.canvas || this.world) this.wake();
      if (!this.isTabHidden() && this.pendingRecoveryReason && this.map === targetMap) {
        const next = this.pendingRecoveryReason;
        this.pendingRecoveryReason = null;
        void this.recover(next);
      }
    }
  }

  public fetchSyntheticBlob(): Promise<Blob> {
    if (!this.syntheticBlobPromise) {
      const url = wasmAssetUrl('synthetic.knznav');
      this.syntheticBlobPromise = fetch(url, { cache: 'no-cache' }).then(async (res) => {
        if (!res.ok) throw new Error(`Failed to fetch synthetic station (${res.status})`);
        return res.blob();
      });
      this.syntheticBlobPromise.catch(() => {
        this.syntheticBlobPromise = null;
      });
    }
    return this.syntheticBlobPromise;
  }

  /**
   * Choose and attach the backend once. Later opens replace only the station, in
   * the same wasm module, after the new archive is ready and still wanted.
   */
  public async openBlob(
    blob: Blob,
    opts: {
      source: 'synthetic' | 'knznav';
      verify?: 'full' | 'index' | 'none';
      signal?: AbortSignal;
      initialViewMode?: ViewMode;
      initialExplode?: number;
      initialCutawayMode?: CutawayMode;
      positionAvailable?: boolean;
      deferMount?: boolean;
      worldEpoch?: number;
    },
  ): Promise<OpenedStationResult | null> {
    const seq = ++this.openSeq;
    const isStale = () => seq !== this.openSeq || Boolean(opts.signal?.aborted);

    // Abort any earlier in-flight open immediately so its attach cancels and frees its resources.
    this.activeOpenController?.abort();
    const controller = new AbortController();
    this.activeOpenController = controller;
    const onExternalAbort = () => controller.abort();
    opts.signal?.addEventListener('abort', onExternalAbort, { once: true });

    try {
      const openFirst = () => openMapWithFallback({
        modules: this.getModules(),
        blob,
        only: this.stickyBackend,
        verify: opts.verify ?? 'full',
        signal: controller.signal,
        makeCanvas: this.makeCanvas,
        create: (module, pkg) => {
          const session = new module.glue.KnzSession(pkg);
          let map: KnzMap | null = null;
          try {
            map = module.glue.KnzMap.world();
            map.mount(pkg, session);
            this.configureMap(map);
          } catch (err) {
            map?.onGpuLost(null);
            map?.free();
            session.free();
            throw err;
          }
          const createdMap = map;
          return {
            map: createdMap,
            session,
            free() {
              createdMap.free();
              session.free();
            },
          };
        },
      });

      if (this.map && this.module) {
        const start = performance.now();
        const pkg = await openPackage(this.module.glue, blob, opts.verify ?? 'full');
        if (isStale()) {
          pkg.free();
          return null;
        }
        const ready = performance.now();
        let session: KnzSession | null = null;
        try {
          session = new this.module.glue.KnzSession(pkg);
          if (opts.worldEpoch === undefined) {
            this.map.mount(pkg, session);
          } else if (this.map.mountRequested(pkg, session, opts.worldEpoch) === undefined) {
            session.free();
            pkg.free();
            return null;
          }
          // Rust validates Stage 0 before it replaces the existing mount.
          this.releaseStation();
        } catch (err) {
          session?.free();
          pkg.free();
          this.wake();
          throw err;
        }
        this.pkg = pkg;
        this.session = session;
        this.timings = { moduleMs: 0, openMs: ready - start, mapMs: performance.now() - ready, gpuMs: 0 };
      } else {
        const result = await openFirst();
        if (result.cancelled) return null;
        if (isStale()) {
          result.canvas.remove();
          result.made.free();
          result.pkg.free();
          return null;
        }
        if (result.tried.length > 0 && result.backend === 'webgl2') this.stickyBackend = 'webgl2';
        this.routeEpoch++;
        this.module = result.module;
        this.pkg = result.pkg;
        this.session = result.made.session;
        this.map = result.map;
        this.canvas = result.canvas;
        this.backend = result.backend;
        this.gpuDesc = result.map.gpuDescription() ?? null;
        this.tried = result.tried;
        this.timings = result.timings;
        this.reader = new FrameReader(result.module.memory, result.map);
      }
      this.currentBlob = blob;
      this.currentSource = opts.source;
      this.lastViewportKey = '';

      if (this.canvas && this.container && !opts.deferMount) {
        this.mountCanvasInternal(this.canvas);
      }

      const info = JSON.parse(this.pkg.infoJson()) as PkgInfo;
      const rawPois = JSON.parse(this.pkg.poisJson()) as PkgPoi[];
      const qpRes = JSON.parse(this.session.call('position.quick_picks', '')) as { picks?: QuickPickItem[] };
      let categoriesRes: RustCategoriesResponse | null = null;
      try {
        categoriesRes = JSON.parse(this.session.call('search.categories', '')) as RustCategoriesResponse;
      } catch {
        categoriesRes = null;
      }
      const station = buildStationFromPackage(info, rawPois, qpRes.picks ?? [], {
        source: opts.source,
        sizeBytes: blob.size,
        categories: categoriesRes,
      });

      // Calibration is optional and its package can close before the request returns.
      if (opts.source === 'knznav') void this.world?.transit?.stationOpened(station.meta.id, this.pkg).catch(() => {});
      this.levelIdsByIndex = info.levels.map((l) => l.level_id);
      this.levelIdsByFloor = info.floors.map((f) => f.canonical_level_id);
      this.levelAlias = station.levelAlias;

      const catRes = JSON.parse(this.map.call('map.labels_catalog', '')) as {
        labels: RustLabelCatalogEntry[];
      };
      this.catalog = catRes.labels;

      // Apply initial floor, view mode, and default position pin.
      if (station.defaultLevelId) {
        try {
          this.map.call('map.set_floor', JSON.stringify({ level_id: station.defaultLevelId }));
        } catch {
          /* keep map default */
        }
      }
      if (opts.initialViewMode === '3d') {
        this.viewMode = '3d';
        this.map.call('map.set_mode', JSON.stringify({ mode: 'oblique_3d' }));
        if (opts.initialCutawayMode != null) {
          this.map.call('map.set_cutaway_mode', JSON.stringify({ mode: opts.initialCutawayMode }));
        }
        if (opts.initialExplode != null) {
          this.map.call('map.set_explode', JSON.stringify({ factor: opts.initialExplode }));
        }
      } else {
        this.viewMode = '2d';
        this.map.call('map.set_mode', JSON.stringify({ mode: 'plan_2d' }));
      }
      if (opts.worldEpoch === undefined) this.map.call('map.frame_station', '');

      if (opts.positionAvailable !== false && station.hereNodeId) {
        try {
          this.session.call(
            'position.pin',
            JSON.stringify({ at: { node_id: station.hereNodeId }, timestamp_ms: clock.now() }),
          );
        } catch {
          /* station may have no walkable node */
        }
      }

      this.applyViewport(true);
      this.syncViewFromDescribe();
      if (!this.canvas && !this.recovering && !this.world?.flat) {
        // A previous loss may have exhausted both retries. Never report a
        // healthy switch while keeping a map permanently detached.
        await this.recover('Opening station after GPU loss');
        if (isStale()) return null;
      } else if (!opts.deferMount && this.canvas) {
        this.renderOnce(0);
        this.wake();
      }
      this.publishDebugHandle();

      return {
        station,
        backend: this.module.backend,
        tried: this.tried,
        timings: this.timings,
      };
    } finally {
      if (this.activeOpenController === controller) this.activeOpenController = null;
      opts.signal?.removeEventListener('abort', onExternalAbort);
    }
  }

  private mountCanvasInternal(canvas: HTMLCanvasElement): void {
    if (!this.container) return;
    for (const c of Array.from(this.container.querySelectorAll('canvas'))) {
      if (c !== canvas) c.remove();
    }
    if (canvas.parentElement !== this.container) {
      this.container.appendChild(canvas);
    }
  }

  /** Attach the prepared canvas into the DOM host and present the first frame. */
  public mountCanvas(): void {
    if (!this.canvas || !this.map) return;
    this.mountCanvasInternal(this.canvas);
    this.applyViewport(true);
    this.renderOnce(0);
    this.wake();
  }

  /** Release JS handles only after Rust replaced or evicted its mount. */
  public releaseStation(): void {
    this.routeEpoch++;
    this.lastRouteFramed = null;
    this.session?.free();
    this.pkg?.free();
    this.session = null;
    this.pkg = null;
    this.currentBlob = null;
    this.lastRecovery = null;
    this.userBlocks = null;
    this.levelIdsByIndex = [];
    this.levelIdsByFloor = [];
    this.levelAlias = {};
    this.catalog = [];
    this.view = null;
    this.viewDirty = false;
    this.lastAzimuthRad = Number.NaN;
    this.lastLoadProgressKey = '';
    this.loadNoProgressTicks = 0;
    this.buildFailed = false;
    this.setMapError(null);
    this.lastFrameOut = null;
    this.lastLabelCount = 0;
    this.lastObstaclesKey = '';
    this.lastPipKey = '';
    this.lastPipResponse = null;
    this.lastResultSetKey = '';
    this.lastMarkersKey = '';
  }

  public dispose(): void {
    this.openSeq++;
    this.activeOpenController?.abort();
    this.activeOpenController = null;
    this.abortRecoveryWait();
    this.activeRecoveryReason = null;
    this.pendingRecoveryReason = null;
    this.stopLoop();
    this.map?.unmount();
    this.releaseStation();
    if (this.world) this.world.dispose();
    else {
      this.map?.onGpuLost(null);
      this.map?.free();
    }
    this.world = null;
    this.canvas?.remove();
    this.map = null;
    this.module = null;
    this.canvas = null;
    this.reader = null;
    this.backend = null;
    this.gpuDesc = null;
  }

  private publishDebugHandle(): void {
    if (typeof window === 'undefined') return;
    (window as unknown as Record<string, unknown>).__knzWeb = {
      backend: this.backend,
      stickyBackend: this.stickyBackend ?? null,
      ...(this.world?.assets.calibration && this.world.transit && { demo: this.world.transit, world: this.world }),
      gpu: this.gpuDesc,
      tried: this.tried,
      timings: this.timings,
      labelCount: this.catalog.length,
      canvas: this.canvas,
      view: () => this.getView(),
      load: () =>
        this.lastFrameOut
          ? {
              stage: this.lastFrameOut.loadStage,
              activeFloor3d: this.lastFrameOut.activeFloor3d,
              readyFloors: this.lastFrameOut.readyFloorsCount,
              totalFloors: this.lastFrameOut.totalFloorsCount,
              floors3dMask: this.lastFrameOut.floors3dMask,
              floorsPlanMask: this.lastFrameOut.floorsPlanMask,
              loadI: this.lastFrameOut.loadI,
            }
          : null,
      routeEpoch: () => this.routeEpoch,
      lastRouteFramed: () => this.lastRouteFramed,
      recoveryCount: () => this.recoveryCount,
      mapError: () => this.mapError,
      recover: (why?: string) => this.recover(why ?? 'Manual recovery'),
    };
  }

  /* ─────────────────────────── render loop ─────────────────────────── */

  public wake(): void {
    if (this.running || this.suspended || this.recovering || !this.map || this.mapError?.kind === 'gpu') return;
    this.running = true;
    this.lastTime = performance.now();
    this.rafId = requestAnimationFrame(this.tick);
  }

  private stopLoop(): void {
    this.running = false;
    if (this.rafId) {
      cancelAnimationFrame(this.rafId);
      this.rafId = 0;
    }
    if (this.slowTimerId !== null) {
      clearTimeout(this.slowTimerId);
      this.slowTimerId = null;
    }
  }

  private tick = (now: number): void => {
    this.rafId = 0;
    if (!this.map || this.suspended || this.mapError?.kind === 'gpu') {
      this.running = false;
      return;
    }
    const dt = Math.min(0.1, Math.max(0, (now - this.lastTime) / 1000));
    this.lastTime = now;
    const out = this.renderOnce(dt);
    if (!out) {
      this.running = false;
      return;
    }
    if (out.surfaceStatus === SURFACE.LOST) {
      this.running = false;
      this.scheduleOrRecover('GPU device lost');
      return;
    }
    let stillLoading = false;
    if (!this.buildFailed && out.loadStage < LOAD_STAGE.COMPLETE) {
      // Advance Stage 1 / Stage 2 within <= 4 ms and draw at least one more frame to show the new batch.
      const progressKey = `${out.loadStage}:${out.floorsPlanMask}:${out.floors3dMask}:${out.readyFloorsCount}`;
      const nextStage = this.map.stepLoad(out.pacing === PACING.FULL ? 2.0 : 4.0);
      const buildErr = this.map.takeBuildError?.();
      if (buildErr) {
        console.error('[knz-web] map build failed:', buildErr);
        this.buildFailed = true;
        this.lastLoadProgressKey = '';
        this.loadNoProgressTicks = 0;
        this.setMapError({ kind: 'build', detail: buildErr });
      } else {
        const progressed = nextStage !== out.loadStage || progressKey !== this.lastLoadProgressKey;
        this.lastLoadProgressKey = progressKey;
        if (progressed) {
          this.loadNoProgressTicks = 0;
          stillLoading = true;
        } else if (
          out.surfaceStatus !== SURFACE.SKIPPED &&
          out.pacing !== PACING.IDLE &&
          this.loadNoProgressTicks < Math.max(4, out.totalFloorsCount + 4)
        ) {
          this.loadNoProgressTicks++;
          stillLoading = true;
        }
      }
    } else {
      this.lastLoadProgressKey = '';
      this.loadNoProgressTicks = 0;
    }
    // Corridor motion has no station scene to request the next sample.
    if (out.pacing === PACING.IDLE && !stillLoading && !this.world?.transit?.animating) {
      this.running = false;
      return;
    }
    if (out.pacing === PACING.FULL) {
      this.rafId = requestAnimationFrame(this.tick);
      return;
    }
    // Cooperative Stage 1/2 slicing when idle/slow: keep frames responsive while finishing quickly.
    const delayMs = stillLoading ? 16 : 33;
    this.slowTimerId = setTimeout(() => {
      this.slowTimerId = null;
      if (!this.running || !this.map || this.suspended) return;
      this.rafId = requestAnimationFrame(this.tick);
    }, delayMs);
  };

  private renderOnce(dt: number): FrameOut | null {
    if (!this.map || !this.reader) return null;
    this.world?.transit?.frame(this.reducedMotion);
    const shown = this.map.renderFrame(dt);
    const out = this.reader.frameOut();
    this.world?.sync();
    this.lastFrameOut = out;
    this.lastLabelCount = shown;

    let idx = 0;
    this.reader.eachLabel(shown, (labelId, x, y, tier, flags, depth) => {
      let slot = this.labelPool[idx];
      if (!slot) {
        slot = { labelId, x, y, tier, flags, depth };
        this.labelPool[idx] = slot;
      } else {
        slot.labelId = labelId;
        slot.x = x;
        slot.y = y;
        slot.tier = tier;
        slot.flags = flags;
        slot.depth = depth;
      }
      idx++;
    });
    this.lastLabelCount = idx;

    const gpuErr = this.map.takeGpuError();
    if (gpuErr) {
      console.error('[knz-web] GPU error:', gpuErr);
    }

    if (out.pacing === PACING.FULL) {
      this.syncAzimuthFast();
    } else if (this.viewDirty) {
      this.syncViewFromDescribe();
    }

    const snap = this.currentSnapshot();
    for (const listener of this.frameListeners) {
      listener(snap);
    }
    return out;
  }

  /** Zero-JSON, zero-allocation camera azimuth poll for 60 Hz compass updates. */
  private syncAzimuthFast(): void {
    if (!this.map) return;
    const az = this.map.cameraAzimuthRad();
    if (!Number.isFinite(az) || az === this.lastAzimuthRad) return;
    this.lastAzimuthRad = az;
    if (this.view) this.view.azimuth_rad = az;
    this.bearingListener?.(az);
  }

  private syncViewFromDescribe(): void {
    if (!this.map) return;
    try {
      const desc = JSON.parse(this.map.describe()) as { view: RustMapView };
      this.view = desc.view;
      this.viewDirty = false;
      this.lastAzimuthRad = desc.view.azimuth_rad;
      this.bearingListener?.(desc.view.azimuth_rad);
    } catch {
      /* map freed */
    }
  }

  /* ─────────────────────────── map commands ─────────────────────────── */

  public mapCall<T = RustMapView>(method: string, payload?: unknown): T | null {
    if (!this.map) return null;
    try {
      const raw = this.map.call(method, payload === undefined ? '' : JSON.stringify(payload));
      const parsed = JSON.parse(raw) as T;
      if (parsed && typeof parsed === 'object' && 'azimuth_rad' in (parsed as Record<string, unknown>)) {
        this.view = parsed as unknown as RustMapView;
        this.viewDirty = false;
        this.lastAzimuthRad = this.view.azimuth_rad;
        this.bearingListener?.(this.view.azimuth_rad);
      } else if (method === 'map.frame_route' || method === 'map.focus_poi' || method === 'map.reset_north') {
        this.viewDirty = true;
      }
      this.wake();
      return parsed;
    } catch (err) {
      // A walking session can still emit station-local display updates
      // while its floors are evicted. Rust remains the command authority.
      if (this.world && err instanceof Error && err.message.startsWith('no_station:')) return null;
      console.warn(`[knz-web] map.call(${method}) failed:`, err);
      return null;
    }
  }

  public gesture(
    cx: number,
    cy: number,
    panDx: number,
    panDy: number,
    zoomFactor: number,
    dAzimuthRad: number,
    dTiltRad: number,
  ): void {
    if (!this.map) return;
    this.map.gesture(cx, cy, panDx, panDy, zoomFactor, dAzimuthRad, dTiltRad);
    if (dAzimuthRad !== 0) {
      this.syncAzimuthFast();
    }
    if (zoomFactor !== 1) {
      const span = this.map.cameraSpanM();
      if (this.view && Number.isFinite(span)) {
        this.view.span_m = span;
      }
      this.viewDirty = true;
    } else if (dTiltRad !== 0) {
      this.viewDirty = true;
    }
    this.wake();
  }

  /** Finalises a tilt gesture, snapping pitch < 8° cleanly back to exact 2D ortho. */
  public gestureEnd(): RustMapView | null {
    return this.mapCall<RustMapView>('map.gesture_end');
  }

  public pick(xPt: number, yPt: number, select = true): RustPickHit | null {
    const res = this.mapCall<{ hit: RustPickHit | null }>('map.pick', { x_pt: xPt, y_pt: yPt, select });
    return res?.hit ?? null;
  }

  public setMode(mode: ViewMode): void {
    this.viewMode = mode;
    this.mapCall('map.set_mode', { mode: mode === '3d' ? 'oblique_3d' : 'plan_2d' });
    this.applyViewport();
  }

  public setFloor(levelId: string): void {
    if (!levelId) return;
    this.mapCall('map.set_floor', { level_id: levelId });
  }

  public setExplode(factor: number): void {
    this.mapCall('map.set_explode', { factor: Math.max(1, Math.min(4, factor)) });
  }

  /** 3D shows the active storey alone (`single_floor`) or "All floors" (`stack`). */
  public setCutawayMode(mode: CutawayMode): void {
    this.mapCall('map.set_cutaway_mode', { mode });
  }

  public focusPoi(poiId: string, select = true): boolean {
    const res = this.mapCall<{ focused: boolean }>('map.focus_poi', { poi_id: poiId, select });
    return res?.focused ?? false;
  }

  public clearSelection(): void {
    this.mapCall('map.clear_selection');
  }

  public setResultSet(poiIds: readonly string[]): void {
    if (!this.map) return;
    const key = poiIds.join('\0');
    if (key === this.lastResultSetKey) return;
    this.lastResultSetKey = key;
    this.mapCall('map.set_result_set', { poi_ids: poiIds });
  }

  public setMarkers(markers: readonly RustMarkerInput[]): void {
    if (!this.map) return;
    const key = JSON.stringify(markers);
    if (key === this.lastMarkersKey) return;
    this.lastMarkersKey = key;
    this.mapCall('map.set_markers', { markers });
  }

  public frameStation(): void {
    this.mapCall('map.frame_station');
  }

  public frameRoute(): boolean {
    const res = this.mapCall<{ framed: boolean }>('map.frame_route');
    const framed = res?.framed ?? false;
    this.lastRouteFramed = framed;
    return framed;
  }

  public flyTo(opts: {
    east?: number;
    north?: number;
    span_m?: number;
    azimuth_rad?: number;
    tilt_rad?: number;
    follow?: boolean;
    duration_ms?: number;
  }): void {
    if (this.world?.returnToWalk(opts)) return;
    this.mapCall('map.fly_to', opts);
  }

  public resetNorth(viewMode: ViewMode): void {
    const res = this.mapCall<Record<string, never>>('map.reset_north');
    if (res === null) {
      this.flyTo({ azimuth_rad: viewMode === '3d' ? REST_AZIMUTH_3D : 0 });
    }
  }

  /* ─────────────────────────── session commands ─────────────────────────── */

  public sessionCall<T = unknown>(method: string, payload?: unknown): T | null {
    if (!this.session) return null;
    let parsed: T;
    try {
      const raw = this.session.call(method, payload === undefined ? '' : JSON.stringify(payload));
      parsed = JSON.parse(raw) as T;
      this.wake();
    } catch (err) {
      console.warn(`[knz-web] session.call(${method}) failed:`, err);
      return null;
    }
    // After the call returns: the listener may call the session again (`nav.guidance`).
    if (this.routeSyncListener && ROUTE_SYNC_METHOD.test(method) && method !== 'nav.guidance' && isRouteSyncReply(parsed)) {
      this.routeSyncListener(method, parsed);
    }
    return parsed;
  }

  /**
   * Hears every `nav.*`, `position.*`, `asset.*` and `overlay.*` reply that names a `route_revision`,
   * whichever caller made the call, so a replacement or withdrawal of the trip's route is never lost.
   */
  public setRouteSyncListener(fn: ((method: string, reply: RustRouteSyncReply) => void) | null): void {
    this.routeSyncListener = fn;
  }

  /** `nav.guidance`: catches up on a route replaced or withdrawn in a reply nobody read. */
  public navGuidance(): RustNavGuidanceResponse | null {
    return this.sessionCall<RustNavGuidanceResponse>('nav.guidance');
  }

  /* ───────────────────── place content (sidecar .zip) ───────────────────── */

  /**
   * Hands a sidecar archive to the core, which keeps a reference to `bytes` and joins its
   * `stores.json` to the open package by exact `poi_id`. Throws `code: message` on a broken
   * archive; the previous sidecar and the package stay as they were. A new station opens a
   * new session, which starts without one.
   */
  public loadSidecar(bytes: Uint8Array): void {
    if (!this.session) throw new Error('no_session: no station is open');
    this.session.loadSidecar(bytes);
  }

  public contentSummary(lang: Lang): ContentSummary | null {
    return this.sessionCall<ContentSummary>('content.summary', { lang });
  }

  public clearSidecar(): void {
    this.sessionCall('content.clear_sidecar');
  }

  /** The hero photo bytes of `poiId` from the sidecar, or `null`. */
  public contentImage(poiId: string): Uint8Array | null {
    if (!this.session) return null;
    try {
      const bytes = this.session.contentImage(poiId);
      return bytes.byteLength > 0 ? bytes : null;
    } catch (err) {
      console.warn(`[knz-web] contentImage(${poiId}) failed:`, err);
      return null;
    }
  }

  /**
   * Gives the session exactly `blockedIds` as user blocks, by changing only what differs: each change
   * revalidates the trip's route, so clearing and blocking all again would reopen what stays closed.
   * Reopenings go first, so a swap never leaves the trip without a route on the way.
   */
  public syncBlockedAssets(blockedIds: readonly string[]): void {
    const session = this.session;
    if (!session) return;
    if (this.userBlocks?.session !== session) this.userBlocks = { session, ids: new Set() };
    const synced = this.userBlocks.ids;
    const next = new Set(blockedIds);
    for (const id of [...synced]) {
      if (!next.has(id) && this.sessionCall('asset.unblock', { asset_id: id })) synced.delete(id);
    }
    for (const id of next) {
      if (!synced.has(id) && this.sessionCall('asset.block', { asset_id: id })) synced.add(id);
    }
  }

  public planRoute(opts: {
    from: LocationInput;
    to: LocationInput;
    profile: RouteProfile;
    originLabel: L10n;
    destLabel: L10n;
    guidance: boolean;
  }): { outcome: RustRouteOutcome; guided: GuidedRoute | null } | null {
    const rustProfile = opts.profile === 'stepfree' ? 'step_free' : 'fastest';
    const preferIndoor = opts.profile === 'indoor';
    const outcome = this.sessionCall<RustRouteOutcome>('route.plan', {
      from: opts.from,
      to: opts.to,
      profile: rustProfile,
      prefer_indoor: preferIndoor,
      now_unix_ms: clock.now(),
      guidance: opts.guidance,
      labels: {
        origin: opts.originLabel,
        destination: opts.destLabel,
      },
    });
    if (!outcome) return null;
    const guided =
      outcome.outcome === 'route'
        ? adaptRustRoute(outcome, this.levelIdsByIndex, this.levelAlias)
        : null;
    return { outcome, guided };
  }

  public clearRoute(): void {
    this.invalidateRoutes();
    this.sessionCall('route.clear');
  }

  /** Plans the preview again on its next read: the core no longer has the route it showed. */
  public invalidateRoutes(): void {
    this.routeEpoch++;
    this.lastRouteFramed = null;
  }

  public searchPois(
    query: string,
    lang: import('../domain/types.ts').Lang,
    poiById: ReadonlyMap<string, import('../domain/types.ts').Poi>,
    fromNodeId?: number,
    profile: RouteProfile = 'fastest',
  ): AdaptedSearchHit[] {
    if (!this.session) return [];
    const trimmed = query.trim();
    if (!trimmed) return [];
    const rank = fromNodeId ? walkRank(fromNodeId, profile) : undefined;
    const res = this.sessionCall<RustSearchResponse>('search.query', {
      text: trimmed,
      lang,
      rank_by_walking: rank,
      limit: 60,
    });
    if (res && res.hits.length > 0) {
      return adaptSearchHits(res.hits, poiById);
    }
    const fallbackCat = kanaFallbackCategory(trimmed);
    if (fallbackCat) {
      const catRes = this.sessionCall<RustSearchResponse>('search.query', {
        text: '',
        category: fallbackCat,
        lang,
        rank_by_walking: rank,
        limit: 60,
      });
      if (catRes && catRes.hits.length > 0) {
        return adaptSearchHits(catRes.hits, poiById);
      }
    }
    return [];
  }

  public queryResultSet(
    opts: {
      category?: string | null;
      text?: string | null;
      /** BCP-47 UI language: Rust resolves names and the highlight range in it. */
      lang: import('../domain/types.ts').Lang;
      levelId?: string | null;
      paid?: 'paid' | 'free' | null;
      accessibleOnly?: boolean;
      fromNodeId?: number;
      profile?: RouteProfile;
      /** Rows to ask for; defaults to 200. */
      limit?: number;
    },
    poiById: ReadonlyMap<string, import('../domain/types.ts').Poi>,
  ): AdaptedSearchHit[] {
    this.lastRecovery = null;
    if (!this.session) return [];
    const payload: Record<string, unknown> = {
      lang: opts.lang,
      limit: opts.limit ?? 200,
    };
    if (opts.category) payload.category = opts.category;
    const trimmed = opts.text?.trim() ?? '';
    if (trimmed) payload.text = trimmed;
    if (opts.levelId) payload.level_id = opts.levelId;
    if (opts.paid) payload.paid = opts.paid;
    if (opts.accessibleOnly) payload.accessible_only = true;
    if (opts.fromNodeId) {
      payload.rank_by_walking = walkRank(opts.fromNodeId, opts.profile);
    }
    const res = this.sessionCall<RustSearchResponse>('search.query', payload);
    if (res && res.hits.length > 0) {
      return adaptSearchHits(res.hits, poiById);
    }
    this.lastRecovery = res?.recovery ?? null;
    if (!opts.category && trimmed) {
      const fallbackCat = kanaFallbackCategory(trimmed);
      if (fallbackCat) {
        const catRes = this.sessionCall<RustSearchResponse>('search.query', {
          ...payload,
          text: '',
          category: fallbackCat,
        });
        if (catRes && catRes.hits.length > 0) {
          return adaptSearchHits(catRes.hits, poiById);
        }
      }
    }
    return [];
  }

  /** What one tap would show when the last `queryResultSet` came back empty. */
  public lastRecovery: RustEmptyRecovery | null = null;

  /**
   * Walks from `fromNodeId` to every POI in one cached Rust gate-frontier flood. Rust reports real
   * seconds (`walk_s`) and metres (`walk_m`); `costM` converts seconds into the app's cost-metre
   * convention exactly as route previews do, so a row and its preview always agree.
   */
  public walkCostsFrom(fromNodeId: number, profile: RouteProfile = 'fastest'): Map<string, WalkInfo> {
    const costs = new Map<string, WalkInfo>();
    if (!this.session || !fromNodeId) return costs;
    const res = this.sessionCall<RustSearchResponse>('search.query', {
      text: '',
      near: { at: { node_id: fromNodeId } },
      rank_by_walking: walkRank(fromNodeId, profile),
      include_hidden: true,
      limit: 5000,
    });
    if (!res) return costs;
    for (const hit of res.hits) {
      const seconds = hit.walk_s;
      if (seconds == null || !Number.isFinite(seconds)) continue;
      const zone = hit.zone_relation ?? 'same_zone';
      costs.set(hit.poi_id, {
        costM: seconds * WALK_SPEED_MPS,
        walkM: hit.walk_m ?? seconds * WALK_SPEED_MPS,
        seconds,
        zone,
        viaGate: hit.via_gate?.name ?? null,
        outOfService: !!hit.out_of_service,
        rankClass: zone === 'unreachable' ? 2 : zone === 'same_zone' || GATE_BOUNDARY.has(hit.category) ? 0 : 1,
      });
    }
    return costs;
  }

  /** `search.nearest`: per category, a same-zone hero and step-free outage fallbacks. */
  public nearest(categories: string[], lang: import('../domain/types.ts').Lang, fromNodeId: number | undefined, profile: RouteProfile = 'fastest'): RustNearestResponse | null {
    if (!this.session || categories.length === 0) return null;
    const rank = fromNodeId ? walkRank(fromNodeId, profile) : null;
    return this.sessionCall<RustNearestResponse>('search.nearest', {
      categories,
      lang,
      ...(rank ? { rank_by_walking: rank } : {}),
      limit: 1,
    });
  }

  public pinPosition(at: LocationInput): RustPositionResponse | null {
    return this.sessionCall<RustPositionResponse>('position.pin', {
      at,
      timestamp_ms: clock.now(),
    });
  }

  public scrubPosition(target: { progress_m?: number; step_index?: number }): RustPositionResponse | null {
    return this.sessionCall<RustPositionResponse>('position.scrub', {
      ...target,
      timestamp_ms: clock.now(),
    });
  }

  public resetPosition(): void {
    this.sessionCall('position.reset');
  }

  public setFloorPosition(levelId: string, nowMs = clock.now()): RustPositionResponse | null {
    return this.sessionCall<RustPositionResponse>('position.set_floor', {
      level_id: levelId,
      timestamp_ms: Math.round(nowMs),
    });
  }

  /* ─────────────────────────── active nav (`nav.*`) ─────────────────────────── */

  public adaptGuidance(g: RustGuidedRoute | undefined): GuidedRoute | null {
    return adaptRustGuidance(g, this.levelIdsByIndex, this.levelAlias);
  }

  public navStart(opts: {
    mode?: RustNavMode;
    locale?: Lang;
    voice?: RustVoiceMode;
    profile?: RouteProfile;
    preferIndoor?: boolean;
    demoSpeed?: number;
    nowMs?: number;
  }): RustNavResponse | null {
    const rustProfile = opts.profile ? (opts.profile === 'stepfree' ? 'step_free' : 'fastest') : undefined;
    const preferIndoor = opts.preferIndoor ?? (opts.profile !== undefined ? opts.profile === 'indoor' : undefined);
    return this.sessionCall<RustNavResponse>('nav.start', {
      ...(opts.mode ? { mode: opts.mode } : {}),
      ...(opts.locale ? { locale: opts.locale } : {}),
      ...(opts.voice ? { voice: opts.voice } : {}),
      ...(rustProfile ? { profile: rustProfile } : {}),
      ...(preferIndoor !== undefined ? { prefer_indoor: preferIndoor } : {}),
      ...(opts.demoSpeed != null ? { demo_speed: opts.demoSpeed } : {}),
      now_ms: Math.round(opts.nowMs ?? clock.now()),
    });
  }

  public navState(): RustNavResponse | null {
    return this.sessionCall<RustNavResponse>('nav.state');
  }

  public navTick(nowMs = clock.now()): RustNavResponse | null {
    return this.sessionCall<RustNavResponse>('nav.tick', { now_ms: Math.round(nowMs) });
  }

  public navPause(nowMs = clock.now()): RustNavResponse | null {
    return this.sessionCall<RustNavResponse>('nav.pause', { now_ms: Math.round(nowMs) });
  }

  public navResume(nowMs = clock.now()): RustNavResponse | null {
    return this.sessionCall<RustNavResponse>('nav.resume', { now_ms: Math.round(nowMs) });
  }

  public navEnd(nowMs = clock.now()): RustNavResponse | null {
    return this.sessionCall<RustNavResponse>('nav.end', { now_ms: Math.round(nowMs) });
  }

  public navUndoEnd(nowMs = clock.now()): RustNavResponse | null {
    return this.sessionCall<RustNavResponse>('nav.undo_end', { now_ms: Math.round(nowMs) });
  }

  public navStepNext(nowMs = clock.now()): RustNavResponse | null {
    return this.sessionCall<RustNavResponse>('nav.step_through.next', { now_ms: Math.round(nowMs) });
  }

  public navStepPrev(nowMs = clock.now()): RustNavResponse | null {
    return this.sessionCall<RustNavResponse>('nav.step_through.prev', { now_ms: Math.round(nowMs) });
  }

  public navConfirmFloor(levelId: string, nowMs = clock.now()): RustNavResponse | null {
    return this.sessionCall<RustNavResponse>('nav.confirm_floor', {
      level_id: levelId,
      now_ms: Math.round(nowMs),
    });
  }

  public navConfirmArrival(nowMs = clock.now()): RustNavResponse | null {
    return this.sessionCall<RustNavResponse>('nav.confirm_arrival', { now_ms: Math.round(nowMs) });
  }

  public getQuickPicks(): QuickPickItem[] {
    const res = this.sessionCall<{ picks?: QuickPickItem[] }>('position.quick_picks', {});
    return res?.picks ?? [];
  }

  public applyQuickPick(item: QuickPickItem, nowMs = clock.now()): RustPositionResponse | null {
    const payload: Record<string, unknown> = { timestamp_ms: Math.round(nowMs) };
    if (item.poi_id) payload.poi_id = item.poi_id;
    else payload.node_id = item.node_id;
    return this.sessionCall<RustPositionResponse>('position.quick_pick', payload);
  }

  public confirmFloorPosition(levelId: string, nowMs = clock.now()): RustPositionResponse | null {
    return this.sessionCall<RustPositionResponse>('position.confirm_floor', {
      level_id: levelId,
      timestamp_ms: Math.round(nowMs),
    });
  }

  public confirmZonePosition(paid: boolean, nowMs = clock.now()): RustPositionResponse | null {
    return this.sessionCall<RustPositionResponse>('position.confirm_zone', {
      paid,
      timestamp_ms: Math.round(nowMs),
    });
  }

  public scanAnchor(
    input: string | { payload?: string; code?: string; currentLevelId?: string | null },
    nowMs = clock.now(),
  ): RustPositionResponse | null {
    const body: Record<string, unknown> = { timestamp_ms: Math.round(nowMs) };
    if (typeof input === 'string') {
      body.payload = input;
    } else {
      if (input.code) body.code = input.code;
      else if (input.payload) body.payload = input.payload;
      if (input.currentLevelId) body.current_level_id = input.currentLevelId;
    }
    return this.sessionCall<RustPositionResponse>('position.scan_anchor', body);
  }

  public routeFloors(): RustRouteFloor[] {
    const res = this.mapCall<{ floors?: RustRouteFloor[] }>('map.route_floors');
    return res?.floors ?? [];
  }

  public navAcceptReroute(nowMs = clock.now()): RustNavResponse | null {
    return this.sessionCall<RustNavResponse>('nav.reroute.accept', { now_ms: Math.round(nowMs) });
  }

  public navDeclineReroute(nowMs = clock.now()): RustNavResponse | null {
    return this.sessionCall<RustNavResponse>('nav.reroute.decline', { now_ms: Math.round(nowMs) });
  }

  public navSetOptions(opts: {
    mode?: RustNavMode;
    locale?: Lang;
    voice?: RustVoiceMode;
    profile?: RouteProfile;
    preferIndoor?: boolean;
    demoSpeed?: number;
    nowMs?: number;
  }): RustNavResponse | null {
    const rustProfile = opts.profile ? (opts.profile === 'stepfree' ? 'step_free' : 'fastest') : undefined;
    const preferIndoor = opts.preferIndoor ?? (opts.profile !== undefined ? opts.profile === 'indoor' : undefined);
    return this.sessionCall<RustNavResponse>('nav.set_options', {
      ...(opts.mode ? { mode: opts.mode } : {}),
      ...(opts.locale ? { locale: opts.locale } : {}),
      ...(opts.voice ? { voice: opts.voice } : {}),
      ...(rustProfile ? { profile: rustProfile } : {}),
      ...(preferIndoor !== undefined ? { prefer_indoor: preferIndoor } : {}),
      ...(opts.demoSpeed != null ? { demo_speed: opts.demoSpeed } : {}),
      now_ms: Math.round(opts.nowMs ?? clock.now()),
    });
  }

  public showRouteFloor(legIndex: number): void {
    this.mapCall('map.show_route_floor', { leg_index: legIndex });
  }
}

const ROUTE_SYNC_METHOD = /^(nav|position|asset|overlay)\./;

function isRouteSyncReply(reply: unknown): reply is RustRouteSyncReply {
  return typeof reply === 'object' && reply !== null && typeof (reply as RustRouteSyncReply).route_revision === 'number';
}

export const knzRuntime = new KnzWebRuntime();
