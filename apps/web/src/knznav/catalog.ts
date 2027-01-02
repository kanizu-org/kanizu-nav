import type { WorldAssets } from '../wasm/world.ts';
import { gatewayText } from '../lib/clock.ts';
import { CatalogCache, type DownloadOptions, type Release, type StationPackage } from './cache.ts';
import { verifyEnvelope } from './signing.ts';

export type CatalogStation = (StationPackage & { indoor: true; cached: boolean }) | { stationId: string; indoor: false };
export interface CatalogWorld extends WorldAssets {
  stations: Map<string, CatalogStation>;
  withdrawn: Set<string>;
}

function timestamp(value: unknown) {
  // The gateway publishes UTC, with milliseconds. Do not let Date.parse normalise invalid dates.
  if (typeof value !== 'string' || !/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(?:\.\d{3})?Z$/.test(value)) throw new Error('Invalid catalog time');
  const ms = Date.parse(value);
  if (!Number.isFinite(ms) || new Date(ms).toISOString() !== value.replace(/(T\d\d:\d\d:\d\d)Z$/, '$1.000Z')) {
    throw new Error('Invalid catalog time');
  }
  return ms;
}

function stationId(value: unknown, seen: Map<string, unknown>) {
  if (typeof value !== 'string' || !value.trim() || seen.has(value)) throw new Error('Invalid or duplicate station_id');
  return value;
}

function gatewayUrl(path: string, base?: string) {
  const url = new URL(path, base);
  if (/(^|\.)odpt\.org\.?$/i.test(url.hostname) || (url.protocol !== 'https:' &&
    !(url.protocol === 'http:' && ['localhost', '127.0.0.1', '[::1]'].includes(url.hostname)))) {
    throw new Error('Expected a secure gateway URL');
  }
  return url.href;
}

/** One release is a matched, signed pair. A CDN update in progress cannot mix generations. */
export class CatalogClient {
  readonly cache: CatalogCache;
  private url: string;
  private pins: readonly string[];
  private generation?: number;

  constructor(url: string, pins: readonly string[]) {
    this.url = gatewayUrl(url, globalThis.location?.href);
    this.pins = pins;
    this.cache = new CatalogCache(pins);
  }

  async refresh(signal?: AbortSignal): Promise<CatalogWorld> {
    try {
      const [catalog, world] = await Promise.all([
        gatewayText(this.url, signal), gatewayText(new URL('world/index.json', this.url).href, signal),
      ]);
      return await this.open(catalog, world, signal);
    } catch (error) {
      // Independent CDN lifetimes can expose a mixed or superseded release even when both GETs succeed.
      signal?.throwIfAborted();
      const saved = await this.cache.release(this.url);
      if (!saved) throw error;
      return this.open(saved.catalog, saved.world, signal, saved);
    }
  }

  private async open(catalog: string, world: string, signal?: AbortSignal, saved?: Release): Promise<CatalogWorld> {
    const [directory, index] = await Promise.all([
      verifyEnvelope('catalog', catalog, this.pins), verifyEnvelope('world_index', world, this.pins),
    ]);
    if (directory.schema_version !== 1 || !Array.isArray(directory.stations) || index.schema !== 'world-index.v1'
      || !Array.isArray(index.stations) || !Array.isArray(index.lines)) throw new Error('Unsupported catalog or world index');
    const generatedMs = timestamp(directory.generated_at);
    if (generatedMs !== timestamp(index.catalog_generated_at)) throw new Error('Catalog and world index generations differ');

    const packages = new Map<string, StationPackage>();
    for (const entry of directory.stations) {
      const station = stationId(entry.station_id, packages);
      const pkg = entry.package;
      if (typeof pkg?.url !== 'string' || !pkg.url || typeof entry.overlay_url !== 'string' || !entry.overlay_url
        || !Number.isSafeInteger(pkg.size_bytes) || pkg.size_bytes <= 0 || typeof pkg.sha256 !== 'string' || !/^[a-f0-9]{64}$/.test(pkg.sha256)) {
        throw new Error(`Invalid package for ${station}`);
      }
      packages.set(station, {
        stationId: station, sha256: pkg.sha256, sizeBytes: pkg.size_bytes,
        packageUrl: gatewayUrl(pkg.url, this.url), overlayUrl: gatewayUrl(entry.overlay_url, this.url),
      });
    }
    const stations = new Map<string, CatalogStation>();
    const indoorIds: string[] = [];
    for (const entry of index.stations) {
      const id = stationId(entry.station_id, stations);
      const pkg = packages.get(id);
      if (typeof entry.indoor !== 'boolean') throw new Error(`Invalid indoor status for ${id}`);
      if (pkg && entry.indoor) {
        stations.set(id, { ...pkg, indoor: true, cached: false });
        indoorIds.push(id);
      } else {
        // Keep configured railway dots, never stale indoor search hits or shells.
        Object.assign(entry, { indoor: false, car_advice: false, exits: [], facilities: [], shell: [], footprint_e7: [] });
        stations.set(id, { stationId: id, indoor: false });
      }
    }
    await Promise.all([...stations.values()].map(async station => {
      if (station.indoor) station.cached = await this.cache.hasPackage(station);
    }));
    signal?.throwIfAborted();
    // The fallback must match the cached high-water mark and never write back to storage.
    if (saved && saved.generatedMs !== generatedMs) throw new Error('Cached generation mismatch');
    if (this.generation !== undefined && generatedMs < this.generation) throw new Error('Catalog or world index rollback');
    const previous = saved ? saved.indoorIds : await this.cache.accept(this.url, { generatedMs, catalog, world, indoorIds });
    this.generation = generatedMs;
    return {
      index: JSON.stringify(index), tiles: [], stations,
      transitGateway: { base: new URL('transit/', this.url).href, cache: this.cache },
      withdrawn: new Set(previous.filter(id => !stations.get(id)?.indoor)),
      load: async (id: string, options?: DownloadOptions) => {
        const station = stations.get(id);
        if (!station?.indoor || this.generation !== generatedMs) throw new Error('Station unavailable');
        const blob = await this.cache.openPackage(station, options);
        if (this.generation !== generatedMs) throw new Error('Station unavailable');
        station.cached = true;
        return blob;
      },
    };
  }
}
