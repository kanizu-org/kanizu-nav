/**
 * Hero photos from the place-content sidecar, downsampled to fit 800×450 and kept in a
 * least-recently-used cache of object URLs budgeted at 6 MiB of decoded pixels (RGBA,
 * as the browser holds an `<img>` on screen). Evicted and cleared entries are revoked.
 * Cleared whenever the station or its sidecar changes.
 */

export const HERO_CACHE_BUDGET_BYTES = 6 * 1024 * 1024;
export const HERO_MAX_WIDTH = 800;
export const HERO_MAX_HEIGHT = 450;

export interface HeroPhoto {
  url: string;
  width: number;
  height: number;
  /** Decoded size: `width × height × 4`. */
  bytes: number;
}

export type HeroDecoder = (encoded: Uint8Array) => Promise<HeroPhoto | null>;

/** The largest size within `maxW × maxH` keeping the aspect ratio; never upscales. */
export function fitWithin(width: number, height: number, maxW = HERO_MAX_WIDTH, maxH = HERO_MAX_HEIGHT): { width: number; height: number } {
  const scale = Math.min(1, maxW / width, maxH / height);
  return { width: Math.max(1, Math.round(width * scale)), height: Math.max(1, Math.round(height * scale)) };
}

/** Decodes, downsamples on a canvas and re-encodes as JPEG; `null` when the bytes are not an image. */
export const decodeDownsampled: HeroDecoder = async (encoded) => {
  if (typeof createImageBitmap !== 'function' || encoded.byteLength === 0) return null;
  let full: ImageBitmap | null = null;
  try {
    full = await createImageBitmap(new Blob([encoded as BlobPart]));
    const { width, height } = fitWithin(full.width, full.height);
    const canvas = new OffscreenCanvas(width, height);
    const ctx = canvas.getContext('2d');
    if (!ctx) return null;
    ctx.imageSmoothingQuality = 'high';
    ctx.drawImage(full, 0, 0, width, height);
    const blob = await canvas.convertToBlob({ type: 'image/jpeg', quality: 0.85 });
    return { url: URL.createObjectURL(blob), width, height, bytes: width * height * 4 };
  } catch {
    return null;
  } finally {
    full?.close();
  }
};

export class HeroPhotoCache {
  /** Insertion order is recency: the first key is the least recently used. */
  private readonly entries = new Map<string, HeroPhoto>();
  private readonly pending = new Map<string, Promise<HeroPhoto | null>>();
  private total = 0;
  private generation = 0;

  readonly budgetBytes: number;
  private readonly decode: HeroDecoder;
  private readonly revoke: (url: string) => void;

  constructor(budgetBytes = HERO_CACHE_BUDGET_BYTES, decode: HeroDecoder = decodeDownsampled, revoke = (url: string) => URL.revokeObjectURL(url)) {
    this.budgetBytes = budgetBytes;
    this.decode = decode;
    this.revoke = revoke;
  }

  get totalBytes(): number {
    return this.total;
  }

  get size(): number {
    return this.entries.size;
  }

  /** The cached photo of `key`, leaving its recency alone (for render paths). */
  peek(key: string): HeroPhoto | undefined {
    return this.entries.get(key);
  }

  /** The cached photo of `key`, marked most recently used. */
  get(key: string): HeroPhoto | undefined {
    const hit = this.entries.get(key);
    if (hit) {
      this.entries.delete(key);
      this.entries.set(key, hit);
    }
    return hit;
  }

  /** The photo of `key`, decoding `read()` on a miss. `null` when there is none. */
  async load(key: string, read: () => Uint8Array | null): Promise<HeroPhoto | null> {
    const hit = this.get(key);
    if (hit) return hit;
    const inFlight = this.pending.get(key);
    if (inFlight) return inFlight;
    const generation = this.generation;
    const job = (async () => {
      const bytes = read();
      const photo = bytes && bytes.byteLength > 0 ? await this.decode(bytes) : null;
      if (!photo) return null;
      if (generation !== this.generation) {
        // Cleared while decoding: the photo belongs to a station or sidecar that is gone.
        this.revoke(photo.url);
        return null;
      }
      this.put(key, photo);
      return photo;
    })().finally(() => this.pending.delete(key));
    this.pending.set(key, job);
    return job;
  }

  put(key: string, photo: HeroPhoto): void {
    const old = this.entries.get(key);
    if (old) {
      this.entries.delete(key);
      this.total -= old.bytes;
      if (old.url !== photo.url) this.revoke(old.url);
    }
    this.entries.set(key, photo);
    this.total += photo.bytes;
    for (const [oldest, entry] of this.entries) {
      if (this.total <= this.budgetBytes || oldest === key) break;
      this.entries.delete(oldest);
      this.total -= entry.bytes;
      this.revoke(entry.url);
    }
  }

  /** Drops and revokes everything, and orphans decodes still in flight. */
  clear(): void {
    for (const entry of this.entries.values()) this.revoke(entry.url);
    this.entries.clear();
    this.pending.clear();
    this.total = 0;
    this.generation++;
  }
}

/** The app's one cache. */
export const heroPhotos = new HeroPhotoCache();
