declare module '*knz-web.js' {
  export const FRAME_BYTES: number;
  export const LABEL_BYTES: number;

  export const SURFACE: {
    readonly PRESENTED: 0;
    readonly SKIPPED: 1;
    readonly LOST: 2;
  };

  export const PACING: {
    readonly IDLE: 0;
    readonly SLOW: 1;
    readonly FULL: 2;
  };

  export const LOAD_STAGE: {
    readonly STAGE_0_ACTIVE_2D: 0;
    readonly STAGE_1_PLANS: 1;
    readonly STAGE_2_MESHES: 2;
    readonly COMPLETE: 3;
  };

  export const LABEL_SELECTED: number;
  export const LABEL_FLOOR_TAG: number;
  export const LABEL_MARKER: number;
  /** Post-shift degradation levels (`(flags & LABEL_DEGRADE_MASK) >> LABEL_DEGRADE_SHIFT`). */
  export const LABEL_DEGRADE_MASK: number;
  export const LABEL_DEGRADE_SHIFT: number;
  export const DEGRADE: {
    readonly FULL: 0;
    readonly NAME: 1;
    readonly ICON: 2;
    readonly DOT: 3;
  };
  export const LABEL_LEAVING: number;
  export const LABEL_ROUTE_FLOOR: number;
  /** Lower 6 bits of `tier` holding label tier (0-2) or marker class (0-4). */
  export const LABEL_TIER_MASK: number;
  /** Post-shift sticky placement sides (`(tier & LABEL_SIDE_MASK) >> LABEL_SIDE_SHIFT`). */
  export const LABEL_SIDE_MASK: number;
  export const LABEL_SIDE_SHIFT: number;
  export const SIDE: {
    readonly RIGHT: 0;
    readonly LEFT: 1;
    readonly TOP: 2;
    readonly BOTTOM: 3;
  };
  export const MARKER: {
    readonly DESIGNATED_POINT: 0;
    readonly TRANSITION_NEXT: 1;
    readonly TRANSITION_BACK: 2;
    readonly RESULT_PIN: 3;
    readonly SAVED_SPOT: 4;
  };
  export const ABI_VERSION: number;
  export const PIP_ACTIVE: number;
  export const PIP_READY: number;
  export const PIP_ELEVATOR: number;
  export const PIP_CACHED_HIT: number;
  export const PIP_NONE: number;

  export type WasmBackend = 'webgpu' | 'webgl2';
  export const BACKENDS: readonly WasmBackend[];

  export interface KnzPackage {
    free(): void;
    generation(): number;
    infoJson(): string;
    poisJson(): string;
    summaryJson(): string;
    glbRange(path: string): Float64Array;
    floorGlbRange(levelId: string): Float64Array;
    glbCopy(path: string): Uint8Array;
  }

  export interface KnzPackageBuilder {
    free(): void;
    append(chunk: Uint8Array): void;
    filled(): number;
    finish(verify: string): KnzPackage;
  }

  export interface KnzSession {
    free(): void;
    call(method: string, payloadJson: string): string;
    stagePackage(pkg: KnzPackage): boolean;
    /** Replaces the rich-content sidecar with the `.zip` in `bytes` (kept by reference). */
    loadSidecar(bytes: Uint8Array): void;
    /** The sidecar hero photo of `poiId`; empty when it has none. */
    contentImage(poiId: string): Uint8Array;
  }

  export interface KnzTransit {
    openPackage(pkg: KnzPackage, sha256: string): void;
    call(method: string, payloadJson: string): string;
    free(): void;
  }

  export interface KnzMap {
    setRailFrame(frame: string): boolean;
    free(): void;
    mount(pkg: KnzPackage, session: KnzSession): number;
    unmount(): boolean;
    worldState(): string;
    worldBase(bytes: Uint8Array): void;
    worldTile(x: number, y: number, bytes: Uint8Array): void;
    mountRequested(pkg: KnzPackage, session: KnzSession, epoch: number): number | undefined;
    describe(): string;
    attach(canvas: HTMLCanvasElement, backend: string): Promise<string>;
    detach(): void;
    resetGpu(): void;
    onGpuLost(listener?: (() => void) | null): void;
    takeGpuError(): string | undefined;
    takeBuildError?(): string | undefined;
    gpuDescription(): string | undefined;
    setViewport(
      widthPx: number,
      heightPx: number,
      scaleFactor: number,
      padTop: number,
      padRight: number,
      padBottom: number,
      padLeft: number,
    ): void;
    setSuspended(suspended: boolean): void;
    gesture(
      cx: number,
      cy: number,
      panDx: number,
      panDy: number,
      zoomFactor: number,
      dAzimuthRad: number,
      dTiltRad: number,
    ): void;
    renderFrame(dtS: number): number;
    framePtr(): number;
    labelsPtr(): number;
    labelCapacity(): number;
    cameraAzimuthRad(): number;
    cameraSpanM(): number;
    stepLoad(budgetMs: number): number;
    setMaxResident3dFloors(max: number): void;
    call(method: string, payloadJson: string): string;
  }

  export interface KnzWasmGlue {
    default: (moduleOrPath?: unknown) => Promise<unknown>;
    KnzPackage: new (bytes: Uint8Array, verify: string) => KnzPackage;
    KnzPackageBuilder: new (len: number) => KnzPackageBuilder;
    KnzSession: new (pkg: KnzPackage) => KnzSession;
    KnzTransit?: { new(): KnzTransit; newDemo?(): KnzTransit };
    KnzMap: {
      new (pkg: KnzPackage, labelCapacity?: number | null): KnzMap;
      withSession(pkg: KnzPackage, session: KnzSession, labelCapacity?: number | null): KnzMap;
      world(indexJson?: string, labelCapacity?: number | null): KnzMap;
      compiledBackends(): string[];
    };
    knzMemory(): WebAssembly.Memory;
    knzAbiVersion(): number;
  }

  export interface LoadedWasmModule {
    backend: WasmBackend;
    glue: KnzWasmGlue;
    memory: WebAssembly.Memory;
  }

  export type WasmModules = {
    webgpu: () => Promise<KnzWasmGlue>;
    webgl2: () => Promise<KnzWasmGlue>;
  };

  export interface MadeMap<TExtra = Record<string, unknown>> {
    map: KnzMap;
    free(): void;
    session: KnzSession;
    extra?: TExtra;
  }

  export interface OpenMapTimings {
    moduleMs: number;
    openMs: number;
    mapMs: number;
    gpuMs: number;
  }

  export interface OpenMapResult<TMade extends { map: KnzMap; free(): void }> {
    cancelled?: false;
    backend: WasmBackend;
    module: LoadedWasmModule;
    pkg: KnzPackage;
    made: TMade;
    map: KnzMap;
    canvas: HTMLCanvasElement;
    describe: {
      package_generation: number;
      label_count: number;
      view: {
        active_floor: number;
        level_id: string | null;
        mode: 'plan_2d' | 'oblique_3d';
        cutaway: 'single_floor' | 'cutaway' | 'ghost' | 'route_stack';
        cutaway_mode: 'single_floor' | 'stack' | 'stack_ghost' | 'route_stack';
        explode: number;
        explode_requested: number;
        explode_max: number;
        reduced_motion: boolean;
        theme: 'light' | 'dark';
        azimuth_rad: number;
        tilt_rad: number;
        span_m: number;
      };
    };
    tried: { backend: WasmBackend; error: string }[];
    timings: OpenMapTimings;
  }

  export interface OpenMapCancelled {
    cancelled: true;
    tried: { backend: WasmBackend; error: string }[];
  }

  export function webgpuAvailable(): Promise<boolean>;
  export function backendOrder(opts?: { only?: WasmBackend }): Promise<readonly WasmBackend[]>;
  export function initialised(glue: KnzWasmGlue): Promise<KnzWasmGlue>;
  export function webModule(url: string): () => Promise<KnzWasmGlue>;
  export function loadModule(modules: WasmModules, backend: WasmBackend): Promise<LoadedWasmModule>;
  export function loadMapModule(modules: WasmModules, opts?: { only?: WasmBackend }): Promise<LoadedWasmModule>;
  export function attachFresh(
    map: KnzMap,
    backend: WasmBackend,
    makeCanvas: () => HTMLCanvasElement,
  ): Promise<{ cancelled: true } | { cancelled?: false; canvas: HTMLCanvasElement; describe: OpenMapResult<MadeMap>['describe'] }>;

  export function openMapWithFallback<TMade extends { map: KnzMap; free(): void }>(opts: {
    modules: WasmModules;
    blob: Blob;
    makeCanvas: () => HTMLCanvasElement;
    create: (module: LoadedWasmModule, pkg: KnzPackage) => TMade;
    only?: WasmBackend;
    verify?: 'full' | 'index' | 'none';
    signal?: AbortSignal;
    onStage?: (stage: 'module' | 'package' | 'map' | 'gpu', backend: WasmBackend) => void;
    onProgress?: (bytes: number) => void;
  }): Promise<OpenMapResult<TMade> | OpenMapCancelled>;

  export function openPackage(
    wasm: KnzWasmGlue,
    blob: Blob,
    verify?: 'full' | 'index' | 'none',
    onProgress?: (bytes: number) => void,
  ): Promise<KnzPackage>;

  export interface FramePositionOut {
    flags: number;
    tier: number;
    floor: number;
    x: number;
    y: number;
    accuracyRadius: number;
    heading: number;
    accuracyM: number;
    seq: bigint;
  }

  export interface FrameOut {
    pacing: number;
    activeFloor: number;
    viewMode: number;
    surfaceStatus: number;
    visibleLabels: number;
    labelsTotal: number;
    packageGeneration: bigint;
    overlayRevision: bigint;
    position: FramePositionOut;
    loadStage: number;
    activeFloor3d: boolean;
    readyFloorsCount: number;
    totalFloorsCount: number;
    floors3dMask: number;
    floorsPlanMask: number;
    loadI: number;
    pipFlags: number;
    pipTransitionIndex: number;
  }

  export class FrameReader {
    constructor(memory: WebAssembly.Memory, map: KnzMap);
    frameOut(): FrameOut;
    eachLabel(
      count: number,
      visit: (labelId: number, x: number, y: number, tier: number, flags: number, depth: number) => void,
    ): void;
  }

  export function resetNorth(map: KnzMap): Record<string, never>;
}
