/** Bounded offscreen label bitmap cache, capped at 4 MiB. */
const MAX_BYTES = 4 * 1024 * 1024;

interface CacheEntry {
  bitmap: ImageBitmap;
  bytes: number;
}

export class LabelBitmapCache {
  private cache = new Map<string, CacheEntry>();
  private totalBytes = 0;
  private generation = 0n;
  private theme = '';
  private locale = '';
  private dpr = 0;

  invalidateIfNeeded(generation: bigint, theme: string, locale: string, dpr: number): void {
    if (this.generation !== generation || this.theme !== theme || this.locale !== locale || this.dpr !== dpr) {
      this.clear();
      this.generation = generation;
      this.theme = theme;
      this.locale = locale;
      this.dpr = dpr;
    }
  }

  get(key: string): ImageBitmap | undefined {
    return this.cache.get(key)?.bitmap;
  }

  set(key: string, bitmap: ImageBitmap, bytes: number): void {
    this.evictIfNeeded(bytes);
    this.cache.set(key, { bitmap, bytes });
    this.totalBytes += bytes;
  }

  currentSize(): number {
    return this.totalBytes;
  }

  private evictIfNeeded(incoming: number): void {
    while (this.totalBytes + incoming > MAX_BYTES && this.cache.size > 0) {
      const first = this.cache.keys().next().value!;
      const entry = this.cache.get(first);
      if (entry) {
        this.totalBytes -= entry.bytes;
        entry.bitmap.close();
      }
      this.cache.delete(first);
    }
  }

  clear(): void {
    for (const entry of this.cache.values()) entry.bitmap.close();
    this.cache.clear();
    this.totalBytes = 0;
  }
}

/** Non-blue category dot palette. */
export const DOT_PALETTE: Record<string, string> = {
  exit: '#197982',
  gate: '#197982',
  platform: '#197982',
  elevator: '#197982',
  bus: '#197982',
  taxi: '#197982',
  restroom: '#5A6B78',
  locker: '#5A6B78',
  atm: '#5A6B78',
  nursing_room: '#5A6B78',
  waiting_room: '#5A6B78',
  first_aid: '#C8321F',
  aed: '#C8321F',
  information: '#C8321F',
  food: '#8A6D3B',
  shop: '#8A6D3B',
};

export function dotColor(category: string | undefined): string {
  return (category && DOT_PALETTE[category]) || '#5A6B78';
}
