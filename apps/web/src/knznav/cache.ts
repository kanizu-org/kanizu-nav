import { clock } from '../lib/clock.ts';
import { sha256, verifyEnvelope } from './signing.ts';

export interface Release {
  catalog: string;
  world: string;
  generatedMs: number;
  indoorIds: string[];
}
export interface StationPackage {
  stationId: string;
  packageUrl: string;
  sha256: string;
  sizeBytes: number;
  overlayUrl: string;
}
export interface Progress { loadedBytes: number; totalBytes: number; fraction: number }
export interface DownloadOptions {
  signal?: AbortSignal;
  cachedOnly?: boolean;
  onProgress?(progress: Progress): void;
}
type Connection = { saveData?: boolean; type?: string } & Partial<EventTarget>;
export function connectionInfo(): Connection | undefined {
  return (globalThis.navigator as Navigator & { connection?: Connection })?.connection;
}
export function unmetered(connection = connectionInfo()) {
  // No connection information is not permission to spend cellular data.
  return !!connection && !connection.saveData && (connection.type === 'wifi' || connection.type === 'ethernet');
}
export function downloadPolicy(trigger: 'search' | 'tap' | 'zoom', cached: boolean, sizeBytes: number, connection = connectionInfo()) {
  const needsConfirmation = !cached && trigger === 'zoom' && !(unmetered(connection) && sizeBytes < 10_000_000);
  return { needsConfirmation, sizeBytes };
}

const storeName = 'verified';
function openDatabase(): Promise<IDBDatabase | undefined> {
  return new Promise<IDBDatabase>((resolve, reject) => {
    const req = indexedDB.open('stanavi-catalog-v1', 1);
    req.onupgradeneeded = () => req.result.createObjectStore(storeName);
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(req.error);
  }).catch(() => undefined); // Node and browsers without persistent storage.
}

/** Keep read/compare/write in a single IndexedDB transaction, including across tabs. */
class Store {
  private db = openDatabase();
  private memory = new Map<string, unknown>();

  async read<T>(key: string, keyOnly = false): Promise<T | undefined> {
    const db = await this.db;
    if (!db) return (keyOnly && this.memory.has(key) ? key : this.memory.get(key)) as T | undefined;
    return new Promise((resolve, reject) => {
      const store = db.transaction(storeName).objectStore(storeName);
      const request = keyOnly ? store.getKey(key) : store.get(key);
      request.onsuccess = () => resolve(request.result);
      request.onerror = () => reject(request.error);
    });
  }

  async write<T>(key: string, value: T | undefined, guard?: (old: T | undefined) => boolean, signal?: AbortSignal) {
    const db = await this.db;
    signal?.throwIfAborted();
    if (!db) {
      if (!guard || guard(this.memory.get(key) as T | undefined)) {
        if (value === undefined) this.memory.delete(key);
        else this.memory.set(key, value);
      }
      return;
    }
    await new Promise<void>((resolve, reject) => {
      const tx = db.transaction(storeName, 'readwrite');
      const store = tx.objectStore(storeName);
      const abort = () => tx.abort();
      signal?.addEventListener('abort', abort, { once: true });
      tx.oncomplete = () => { signal?.removeEventListener('abort', abort); resolve(); };
      tx.onabort = () => { signal?.removeEventListener('abort', abort); reject(signal?.reason ?? tx.error); };
      const apply = () => value === undefined ? store.delete(key) : store.put(value, key);
      if (!guard) apply();
      else {
        const read = store.get(key);
        read.onsuccess = () => { if (guard(read.result)) apply(); };
      }
    });
  }
}

const packageKey = (p: StationPackage) => JSON.stringify(['package', p.stationId, p.sha256]);
export interface TransitLine { slug: string; railway: string; service_dates: string[]; attribution_id: string }
export type TransitKey = { stationId: string; sha256: string } | { railway: string; serviceDate: string };
function transitKey(key: TransitKey) {
  return JSON.stringify('stationId' in key ? ['calibration', key.stationId, key.sha256] : ['network', key.railway, key.serviceDate]);
}

export class CatalogCache {
  private store = new Store();
  private pins: readonly string[];
  constructor(pins: readonly string[]) { this.pins = pins; }

  release(url: string) { return this.store.read<Release>(url); }

  async accept(url: string, next: Release) {
    let previous: Release | undefined;
    await this.store.write(url, next, old => {
      previous = old;
      return !old || next.generatedMs >= old.generatedMs;
    });
    if (previous && next.generatedMs < previous.generatedMs) throw new Error('Catalog or world index rollback');
    return previous?.indoorIds ?? [];
  }

  async hasPackage(pkg: StationPackage) {
    return !!await this.store.read(packageKey(pkg), true);
  }

  async openPackage(pkg: StationPackage, { signal, cachedOnly, onProgress }: DownloadOptions = {}): Promise<Blob> {
    const key = packageKey(pkg);
    const cached = await this.store.read<Blob>(key);
    signal?.throwIfAborted();
    if (cached) {
      if (cached.size === pkg.sizeBytes && await sha256(await cached.arrayBuffer()) === pkg.sha256) {
        signal?.throwIfAborted();
        return cached;
      }
      await this.store.write(key, undefined);
      throw new Error('Cached package SHA-256 or size mismatch');
    }
    // An eviction after discovery must not turn an automatic open into an unapproved download.
    if (cachedOnly) throw new Error('Station package no longer cached');
    const response = await fetch(pkg.packageUrl, { signal, cache: 'no-store', redirect: 'error' });
    if (!response.ok || !response.body) throw new Error(`Package unavailable (${response.status})`);
    const totalBytes = pkg.sizeBytes;
    const bytes = new Uint8Array(totalBytes);
    const reader = response.body.getReader();
    const cancel = () => { void reader.cancel().catch(() => {}); };
    signal?.addEventListener('abort', cancel, { once: true });
    let loadedBytes = 0;
    try {
      for (;;) {
        signal?.throwIfAborted();
        const { value, done } = await reader.read();
        signal?.throwIfAborted();
        if (done) break;
        if (loadedBytes + value.length > totalBytes) throw new Error('Package exceeds signed size');
        bytes.set(value, loadedBytes);
        loadedBytes += value.length;
        onProgress?.({ loadedBytes, totalBytes, fraction: loadedBytes / totalBytes });
      }
    } catch (error) {
      cancel();
      throw error;
    } finally {
      signal?.removeEventListener('abort', cancel);
      reader.releaseLock();
    }
    if (loadedBytes !== totalBytes) throw new Error('Truncated package');
    if (await sha256(bytes) !== pkg.sha256) throw new Error('Package SHA-256 mismatch');
    signal?.throwIfAborted();
    const blob = new Blob([bytes]);
    await this.store.write(key, blob, undefined, signal);
    signal?.throwIfAborted();
    return blob;
  }

  /** Discovery hints for an offline restart, never a source of trusted train data. */
  async transitIndex(base: string, lines?: TransitLine[]) {
    const id = JSON.stringify(['transit-index', base]);
    if (lines) await this.store.write(id, lines);
    return this.store.read<TransitLine[]>(id);
  }

  /** Supply a signed sidecar to populate the cache, omit it to read offline. No live key exists. */
  async transit(key: TransitKey, envelope?: string) {
    const id = transitKey(key);
    const text = envelope ?? await this.store.read<string>(id);
    if (text === undefined) return undefined;
    const doc = await verifyEnvelope('transit', text, this.pins);
    if ('stationId' in key) {
      if (doc.schema !== 'transit-calibration.v1' || doc.station_id !== key.stationId || doc.package_sha256 !== key.sha256) {
        throw new Error('Calibration does not match package');
      }
    } else {
      const until = doc.valid_until_unix_ms;
      if (doc.schema !== 'transit-network.v1' || doc.railway !== key.railway || doc.service_date !== key.serviceDate || typeof until !== 'number') {
        throw new Error('Network does not match service');
      }
      if (until <= clock.now()) {
        await this.store.write<string>(id, undefined, old => old === text);
        return undefined;
      }
    }
    if (envelope !== undefined) await this.store.write(id, envelope);
    return doc;
  }
}
