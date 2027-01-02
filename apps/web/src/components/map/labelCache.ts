import type { StylePreset } from '../../state/store.ts';

/** Bounded offscreen label bitmap cache, strictly capped at 4 MiB. */
export const MAX_LABEL_CACHE_BYTES = 4 * 1024 * 1024;

export interface CacheEntry {
  bitmap: ImageBitmap;
  bytes: number;
  widthPt: number;
  heightPt: number;
}

export interface RenderedLabelBitmap {
  bitmap: ImageBitmap;
  bytes: number;
  widthPt: number;
  heightPt: number;
}

/** Canvas text cannot read `--sn-font-sans`, so this names the face each preset sets its interface text in. */
export function labelFontFamily(preset: StylePreset): string {
  return `${preset === 'reference' ? '' : '"M PLUS 2", '}"Noto Sans JP", system-ui, -apple-system, sans-serif`;
}

/** Cache key for a place label bitmap, scoped by preset and language so pending renders never collide across switches. */
export function placeLabelCacheKey(
  preset: StylePreset,
  lang: string,
  labelId: number,
  degrade: number,
  selected: boolean,
  stickyTier: number,
): string {
  return `${preset}:${lang}:${labelId}:${degrade}:${selected ? 1 : 0}:${stickyTier}`;
}

/**
 * Inserts an asynchronously rendered label bitmap only when the cache still matches
 * the render's `(generation, theme, lang, dpr)` context; otherwise closes the stale bitmap.
 */
export function commitRenderedLabel(
  cache: LabelBitmapCache | null,
  generation: bigint,
  theme: string,
  lang: string,
  dpr: number,
  key: string,
  rendered: RenderedLabelBitmap | null,
): boolean {
  if (!rendered) return false;
  if (!cache || !cache.matchesContext(generation, theme, lang, dpr)) {
    rendered.bitmap.close();
    return false;
  }
  cache.set(key, rendered.bitmap, rendered.bytes, rendered.widthPt, rendered.heightPt);
  return true;
}

export class LabelBitmapCache {
  private cache = new Map<string, CacheEntry>();
  private totalBytes = 0;
  private generation = -1n;
  private theme = '';
  private lang = '';
  private dpr = 0;
  private readonly maxBytes: number;

  constructor(maxBytes: number = MAX_LABEL_CACHE_BYTES) {
    this.maxBytes = Math.max(0, maxBytes);
  }

  invalidateIfNeeded(generation: bigint, theme: string, lang: string, dpr: number): void {
    if (!this.matchesContext(generation, theme, lang, dpr)) {
      this.clear();
      this.generation = generation;
      this.theme = theme;
      this.lang = lang;
      this.dpr = dpr;
    }
  }

  matchesContext(generation: bigint, theme: string, lang: string, dpr: number): boolean {
    return this.generation === generation && this.theme === theme && this.lang === lang && this.dpr === dpr;
  }

  get(key: string): ImageBitmap | undefined {
    return this.getEntry(key)?.bitmap;
  }

  getEntry(key: string): CacheEntry | undefined {
    const entry = this.cache.get(key);
    if (!entry) return undefined;
    // Promote hit to MRU position for true LRU eviction.
    this.cache.delete(key);
    this.cache.set(key, entry);
    return entry;
  }

  set(key: string, bitmap: ImageBitmap, bytes: number, widthPt = bitmap.width, heightPt = bitmap.height): void {
    const existing = this.cache.get(key);
    if (existing) {
      this.totalBytes -= existing.bytes;
      existing.bitmap.close();
      this.cache.delete(key);
    }
    const cost = Math.max(1, Math.trunc(bytes));
    if (cost > this.maxBytes) {
      bitmap.close();
      return;
    }
    this.evictIfNeeded(cost);
    this.cache.set(key, { bitmap, bytes: cost, widthPt, heightPt });
    this.totalBytes += cost;
  }

  currentSize(): number {
    return this.totalBytes;
  }

  size(): number {
    return this.cache.size;
  }

  private evictIfNeeded(incoming: number): void {
    while (this.totalBytes + incoming > this.maxBytes && this.cache.size > 0) {
      const first = this.cache.keys().next().value;
      if (first === undefined) break;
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

export interface HaloBitmapOptions {
  text: string;
  preset: StylePreset;
  dpr: number;
  selected: boolean;
  tier: number;
  dark: boolean;
}

/**
 * Rasterizes one haloed label text sprite into an `ImageBitmap` offscreen so
 * steady-state frames blit from `LabelBitmapCache` instead of repainting multi-pass shadows.
 * Returns `null` when offscreen canvas / `createImageBitmap` is unavailable.
 */
export async function renderHaloLabelBitmap(
  opts: HaloBitmapOptions,
): Promise<{ bitmap: ImageBitmap; bytes: number; widthPt: number; heightPt: number } | null> {
  if (typeof createImageBitmap !== 'function' || typeof document === 'undefined') return null;
  const dpr = Math.max(1, Math.min(opts.dpr || 1, 3));
  const fontSize = opts.selected || opts.tier === 0 ? 12 : 11.5;
  const weight = opts.selected || opts.tier === 0 ? 700 : 600;
  const font = `${weight} ${fontSize}px ${labelFontFamily(opts.preset)}`;

  const canvas = document.createElement('canvas');
  const ctx = canvas.getContext('2d');
  if (!ctx) return null;

  ctx.font = font;
  const metrics = ctx.measureText(opts.text);
  const padPt = 4;
  const widthPt = Math.ceil(metrics.width + padPt * 2);
  const heightPt = Math.ceil(fontSize * 1.35 + padPt * 2);
  const widthPx = Math.max(1, Math.ceil(widthPt * dpr));
  const heightPx = Math.max(1, Math.ceil(heightPt * dpr));

  canvas.width = widthPx;
  canvas.height = heightPx;
  ctx.scale(dpr, dpr);
  ctx.font = font;
  ctx.textBaseline = 'middle';
  ctx.lineJoin = 'round';
  ctx.lineCap = 'round';
  ctx.lineWidth = 3.2;
  ctx.strokeStyle = opts.dark ? '#171A1F' : '#F4F4F0';
  ctx.fillStyle = opts.selected ? '#0B565A' : opts.dark ? '#F4F4F0' : opts.tier === 0 ? '#15181C' : '#454B54';

  const y = heightPt * 0.5;
  ctx.strokeText(opts.text, padPt, y);
  ctx.fillText(opts.text, padPt, y);

  const bitmap = await createImageBitmap(canvas);
  return { bitmap, bytes: widthPx * heightPx * 4, widthPt, heightPt };
}

/** Non-blue category dot palette (never collides with `#1A73E8` / `#5B9BFF` route ribbon). */
export const DOT_PALETTE: Record<string, string> = {
  exit: '#197982',
  gate: '#197982',
  platform: '#197982',
  elevator: '#197982',
  escalator: '#197982',
  stairs: '#197982',
  ticketing: '#197982',
  bus: '#197982',
  taxi: '#197982',
  information: '#197982',
  restroom: '#5A6B78',
  locker: '#5A6B78',
  atm: '#5A6B78',
  nursing_room: '#5A6B78',
  waiting_room: '#5A6B78',
  first_aid: '#C8321F',
  aed: '#C8321F',
  food: '#8A6D3B',
  shop: '#8A6D3B',
};

export function dotColor(category: string | undefined): string {
  return (category && DOT_PALETTE[category]) || '#5A6B78';
}
