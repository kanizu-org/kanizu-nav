import type { KnzMap, KnzWasmGlue } from '../../../../crates/knz-ffi/web/knz-web.js';
import type { L10n, Station } from '../domain/types.ts';
import { connectionInfo, unmetered, type DownloadOptions, type Progress } from '../knznav/cache.ts';
import type { CatalogStation } from '../knznav/catalog.ts';
import { Transit } from './transit.ts';
import type { TransitGateway } from './transitFeed.ts';
import type { KnzWebRuntime } from './runtime.ts';

export type WorldHit = { name: L10n; distance_m: number } & (
  | { kind: 'station'; station_id: string; indoor: boolean }
  | { kind: 'line'; line_id: string; code: string; color_rgb: number[] }
  | { kind: 'exit'; station_id: string; node_id: number }
  | { kind: 'facility'; station_id: string; poi_id: string; level_id: string; category: string }
);
export type StationHit = Extract<WorldHit, { kind: 'station' }>;
interface WorldLabel {
  station_id: string;
  name: L10n;
  x_pt: number;
  y_pt: number;
  station_codes: string[];
  badges: { code: string; color_rgb: number[] }[];
}
interface Request {
  epoch: number;
  station_id: string;
  phase: 'fetching' | 'opening';
  can_mount: boolean;
}
export interface WorldState {
  station_id: string | null;
  target: string | null;
  wanted_station_id: string | null;
  retry_station_id: string | null;
  download_bytes?: number | null;
  progress?: Progress;
  request: Request | null;
  center: [number, number];
  level: number;
  tile_count: number;
  flying: boolean;
  following_train?: boolean;
  mount_generation?: number;
}
interface WorldTile { x: number; y: number; read(): Uint8Array }
export interface WorldAssets {
  index: string;
  base?: Uint8Array;
  tiles: WorldTile[] | (() => Promise<WorldTile[]>);
  stations?: Map<string, CatalogStation>;
  load(id: string, options?: DownloadOptions): Promise<Blob>;
  calibration?(id: string): string;
  transitGateway?: TransitGateway;
}
export interface WorldHost {
  state(state: WorldState, flat: boolean): void;
  station(station: Station | null): void;
  place(id: string): void;
  inside(query: string): void;
}

export function isStationLink(params: URLSearchParams) {
  return ['bundle', 'poi', 'anchor', 'code', 'node', 'unit'].some(key => params.get(key)?.trim());
}

// Called, not evaluated here: plain Node imports this module too, and has no `import.meta.glob`.
const bundledStations = () => import.meta.glob<string>('../../public/wasm/world/*.knznav', { query: '?url&inline', import: 'default' });
const bundledTiles = () => import('./worldTiles.ts');
/** Fetch the bundled stations and buildings ahead of need; after this the world works offline. */
export const prefetchBundledWorld = () => Promise.all([bundledTiles(), ...Object.values(bundledStations()).map(load => load())]);

/** The tiny synthetic world. Its directory is embedded, so boot needs no discovery, tile or package
 * request. Stations and buildings are chunks of this build, fetched when idle or when the Rust scene needs them. */
export function bundledWorld(demo = false): WorldAssets {
  const files = import.meta.glob<string>('../../public/wasm/world/{world-*.json,*.transit-calibration.v1.json}', {
    eager: true, query: '?url&inline', import: 'default',
  });
  const bytes = (data: string | undefined, path: string) => {
    if (!data?.startsWith('data:')) throw new Error(`Missing bundled world asset: ${path}`);
    return Uint8Array.from(atob(data.slice(data.indexOf(',') + 1)), c => c.charCodeAt(0));
  };
  const decode = (path: string) => bytes(files[path], path);
  const root = '../../public/wasm/world/';
  return {
    index: new TextDecoder().decode(decode(`${root}world-index.v1.json`)),
    base: decode(`${root}world-base.v1.json`),
    tiles: async () => Object.entries((await bundledTiles()).WORLD_TILES).map(([path, data]) => {
      const [x, y] = path.slice(0, -4).split('/').slice(-2).map(Number);
      return { x, y, read: () => bytes(data, path) };
    }),
    async load(id) {
      const path = `${root}${id}.knznav`;
      return new Blob([bytes(await bundledStations()[path]?.(), path)]);
    },
    calibration: demo ? (id) => new TextDecoder().decode(decode(`${root}${id}.transit-calibration.v1.json`)) : undefined,
  };
}

/** The renderer borrows this map. Rust owns the camera, ordering, station
 * leases and epochs. A backend replacement is the only reason to recreate it. */
export class WorldMap {
  readonly map: KnzMap;
  readonly assets: WorldAssets;
  readonly host: WorldHost;
  private readonly runtime: KnzWebRuntime;
  private readonly lineIds: string[];
  private readonly stations: Map<string, { name: L10n; station_codes: string[]; center_e7: [number,number]; exits: { node_id: number; name: L10n }[] }>;
  private pending: { hit: WorldHit; inside?: string } | null = null;
  private work: AbortController | null = null;
  private fetched: { id: string; blob: Blob } | null = null;
  private station: Station | null = null;
  private walking: string | null = null;
  private localGoal: Parameters<KnzWebRuntime['flyTo']>[0] | null = null;
  private previous = '';
  private tiles: WorldTile[] | null = null;
  private tilesWanted = false;
  private disposed = false;
  state: WorldState;
  flat = false;
  transit?: Transit;

  startTransit(glue: KnzWasmGlue) {
    if (this.assets.calibration && glue.KnzTransit?.newDemo) {
      this.transit = new Transit(glue, glue.KnzTransit.newDemo(), this, () => this.runtime.wake());
    } else if (this.assets.transitGateway && glue.KnzTransit) {
      this.transit = new Transit(glue, new glue.KnzTransit(), this, () => this.runtime.wake());
    }
  }

  /** Hand the two session leases to the command host, never retaining a third. */
  enterJourney() {
    this.pending = null;
    this.work?.abort();
    this.work = null;
    this.map.unmount();
    this.runtime.releaseStation();
    this.station = null;
    this.host.station(null);
    this.previous = '';
    this.sync();
  }

  constructor(glue: KnzWasmGlue, assets: WorldAssets, host: WorldHost, runtime: KnzWebRuntime) {
    this.assets = assets;
    this.host = host;
    this.runtime = runtime;
    if (Array.isArray(assets.tiles)) this.tiles = assets.tiles;
    const index = JSON.parse(assets.index);
    this.lineIds = index.lines.map((l: { line_id: string }) => l.line_id);
    this.stations = new Map(index.stations.map((s: { station_id: string }) => [s.station_id, s]));
    this.map = glue.KnzMap.world(assets.index);
    try {
      if (assets.base) this.map.worldBase(assets.base);
      if (assets.stations) {
        this.setPackages();
        connectionInfo()?.addEventListener?.('change', this.connectionChanged);
      } else {
        for (const s of index.stations) {
          if (s.indoor) this.call('set_package', { station_id: s.station_id, cached: true, size_bytes: 0 });
        }
      }
      this.state = JSON.parse(this.map.worldState());
    } catch (error) {
      this.map.free();
      throw error;
    }
  }

  // Rust decides when a station is wanted, including the zoom dwell and size threshold.
  private setPackages() {
    for (const station of this.assets.stations!.values()) {
      if (station.indoor) this.call('set_package', {
        station_id: station.stationId, cached: station.cached, size_bytes: station.sizeBytes, unmetered: unmetered(),
      });
    }
  }

  private connectionChanged = () => {
    this.setPackages();
    this.sync();
    this.runtime.wake();
  };

  private call(method: string, payload: unknown = {}) {
    return JSON.parse(this.map.call(`world.${method}`, JSON.stringify(payload)));
  }

  search(query: string): WorldHit[] { return this.call('search', { query }).results; }
  labels(): WorldLabel[] { return this.call('labels').labels; }
  info(id: string) { return this.stations.get(id); }
  insideStation(): StationHit | undefined {
    const nearby = this.search('').filter((h): h is StationHit => h.kind === 'station' && h.indoor);
    return nearby.find(h => h.station_id === (this.state.target ?? this.state.station_id)) ?? nearby[0];
  }

  pick(x_pt: number, y_pt: number) {
    const { station_id } = this.call('pick', { x_pt, y_pt, select: false });
    const hit = this.search('').find(h => h.kind === 'station' && h.station_id === station_id);
    if (hit) this.select(hit);
  }

  select(hit: WorldHit, inside?: string) {
    if (this.transit?.active) return;
    this.localGoal = null;
    if (hit.kind === 'line') {
      this.call('fly_to', { line_id: hit.line_id });
    } else {
      this.call('set_visible_lines', { line_ids: this.lineIds });
      this.call('fly_to', { station_id: hit.station_id });
    }
    // Inspecting a shell during a walk must never replace its sheet or trip.
    this.pending = this.walking ? null : { hit, inside };
    this.previous = '';
    this.sync();
    this.runtime.wake();
  }

  /** Reserve the walking session in Rust independently of the visible floors.
   * This also makes every other station shell-only until the walk ends. */
  setWalking(active: boolean) {
    const id = active ? this.station?.meta.id ?? null : null;
    if (id === this.walking) return;
    this.walking = id;
    this.localGoal = null;
    this.call('set_journey', id ? { station_id: id } : {});
    this.previous = '';
    this.sync();
    this.runtime.wake();
  }

  /** A locate/follow request is in station-local coordinates, not world ENU. */
  returnToWalk(goal: Parameters<KnzWebRuntime['flyTo']>[0]) {
    if (!this.walking || (this.state.station_id && !this.localGoal)) return false;
    // Live position updates during the flight may omit the original zoom.
    this.localGoal = { ...this.localGoal, ...goal };
    if (this.state.target !== this.walking) {
      this.call('fly_to', { station_id: this.walking });
      this.sync();
      this.runtime.wake();
    }
    return true;
  }

  downloadWanted(id: string) {
    if (id !== this.state.wanted_station_id || !this.state.download_bytes) return;
    this.call('fly_to', { station_id: id });
    this.sync();
    this.runtime.wake();
  }

  retry() {
    this.call('retry');
    this.sync();
    this.runtime.wake();
  }

  restore(old: WorldMap, station: Station | null) {
    this.station = station;
    if (old.walking) this.setWalking(true);
    const { pending } = old;
    if (pending) this.select(pending.hit, pending.inside);
    else this.sync();
  }

  dispose() {
    this.disposed = true;
    if (this.assets.stations) connectionInfo()?.removeEventListener?.('change', this.connectionChanged);
    this.transit?.dispose();
    this.work?.abort();
    this.map.onGpuLost(null);
    this.map.free();
  }

  /** Buildings are scenery: a failed download leaves the map usable, and the next state change asks again. */
  private async fetchTiles() {
    const { tiles } = this.assets;
    if (this.tilesWanted || typeof tiles !== 'function') return;
    this.tilesWanted = true;
    try {
      this.tiles = await tiles();
    } catch (error) {
      console.warn('[knz-web] bundled buildings unavailable:', error);
      return;
    } finally {
      this.tilesWanted = false;
    }
    if (this.disposed) return;
    this.previous = '';
    this.sync();
    this.runtime.wake();
  }

  /** Called after Rust advances the camera, including frames where it unmounts. */
  sync() {
    const raw = this.map.worldState();
    if (raw === this.previous) return;
    this.previous = raw;
    const next: WorldState = JSON.parse(raw);
    if (next.request?.epoch !== this.state.request?.epoch) {
      this.work?.abort();
      this.work = null;
    } else if (this.state.progress) next.progress = this.state.progress;
    this.state = next;
    if (this.fetched?.id !== next.request?.station_id) this.fetched = null;
    if (!next.station_id && this.station && !this.walking) {
      this.runtime.releaseStation();
      this.station = null;
      this.host.station(null);
    }
    this.host.state(next, this.flat);
    // All bundled tiles fit in the engine's cache. Rust evicts them when
    // returning to the world and decides which ones are actually drawn.
    if (!this.flat && next.level !== 0 && !next.tile_count) {
      if (this.tiles) for (const tile of this.tiles) this.map.worldTile(tile.x, tile.y, tile.read());
      else void this.fetchTiles();
    }
    const request = next.request;
    if (this.transit?.active) {
      // The journey owns the session leases. Finish publishing this frame
      // before replacing its scene, just as for an ordinary walking remount.
      const transit = this.transit;
      if (request?.can_mount) queueMicrotask(() => transit.mountRequested(request.epoch));
      return;
    }
    if (request && !this.work && (request.phase === 'fetching' || request.can_mount)) {
      this.work = new AbortController();
      void this.complete(request, this.work.signal);
    }
    if (this.localGoal && !next.flying && (next.station_id || next.target !== this.walking)) {
      const goal = this.localGoal;
      this.localGoal = null;
      if (next.station_id === this.walking) this.runtime.flyTo(goal);
    }
    const intent = this.pending;
    if (!intent || intent.hit.kind === 'line') return;
    const hit = intent.hit;
    if (next.target !== hit.station_id && next.station_id !== hit.station_id) this.pending = null;
    if (next.flying || next.station_id !== hit.station_id || !this.station) return;
    this.pending = null;
    if (intent.inside) this.host.inside(intent.inside);
    const poi = this.station.pois.find(p => hit.kind === 'exit' ? p.nodeId === hit.node_id && p.category === 'exit'
      : hit.kind === 'facility' && p.id === hit.poi_id);
    if (poi) {
      this.runtime.setFloor(poi.levelId);
      this.host.place(poi.id);
    }
  }

  private async complete(request: Request, signal: AbortSignal) {
    const { epoch, station_id } = request;
    try {
      if (station_id === this.walking && request.can_mount) {
        // Let renderFrame finish publishing the old frame before mounting.
        await Promise.resolve();
        if (signal.aborted) return;
        this.runtime.remountWalk(epoch);
        this.sync();
        this.runtime.wake();
        return;
      }
      const blob = this.fetched?.blob ?? await this.assets.load(station_id, {
        signal, cachedOnly: request.phase === 'opening',
        onProgress: progress => {
          if (signal.aborted) return;
          this.state = { ...this.state, progress };
          this.host.state(this.state, this.flat);
        },
      });
      if (signal.aborted) return;
      if (request.phase === 'fetching') {
        if (this.call('fetched', { epoch }).accepted) this.fetched = { id: station_id, blob };
      } else {
        this.fetched = null;
        const result = await this.runtime.openBlob(blob, {
          source: this.assets.stations ? 'knznav' : 'synthetic', worldEpoch: epoch, signal, deferMount: true, positionAvailable: false,
        });
        if (signal.aborted) return;
        if (!result) this.call('failed', { epoch });
        else {
          this.station = result.station;
          this.host.station(this.station);
        }
      }
    } catch (error) {
      if (signal.aborted) return;
      console.warn('[knz-web] station unavailable:', error);
      this.call('failed', { epoch });
    }
    this.sync();
    this.runtime.wake();
  }
}
