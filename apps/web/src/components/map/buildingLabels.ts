import type { L10n, Lang } from '../../domain/types.ts';
import { pickL10n } from '../../i18n/lang.ts';
import type { StylePreset } from '../../state/store.ts';
import { labelFontFamily } from './labelCache.ts';

/**
 * Building name labels (`kind: "building"` catalog entries): background context around the
 * station. Rust decides where each one goes and whether it survives decluttering; this module
 * picks the text and rasterizes the haloed name, with the package's logo to its left.
 */

/** A `kind: "building"` entry of `map.labels_catalog`. */
export interface BuildingCatalogEntry {
  label_id: number;
  name?: L10n;
  building_kind?: 'building' | 'station';
  logo?: string | null;
}

/**
 * The name in the app language. Rust already resolved `ja` and `en`, each falling back to the
 * other; any other language reads the English name, as the package carries no more.
 */
export function buildingLabelText(entry: BuildingCatalogEntry, lang: Lang): string {
  const name = entry.name;
  if (!name) return '';
  return pickL10n(name, lang) || name.ja || name.en || '';
}

/** Logo edge, in points; the gap between logo and name. */
export const LOGO_PT = 16;
export const LOGO_GAP_PT = 4;
const PAD_PT = 4;

/** `[widthPt, heightPt]` of a label sprite: the logo, when there is one, to the left of the name. */
export function buildingSpriteSize(textWidthPt: number, hasLogo: boolean, fontSize: number): [number, number] {
  const logo = hasLogo ? LOGO_PT + LOGO_GAP_PT : 0;
  return [Math.ceil(textWidthPt + logo + PAD_PT * 2), Math.ceil(Math.max(fontSize * 1.35, hasLogo ? LOGO_PT : 0) + PAD_PT * 2)];
}

/** Aspect-fits a source image of `naturalWidth × naturalHeight` centered inside a `box × box` square. */
export function fitLogoBox(naturalWidth: number, naturalHeight: number, box: number): { x: number; y: number; w: number; h: number } {
  if (!(naturalWidth > 0 && naturalHeight > 0 && Number.isFinite(naturalWidth) && Number.isFinite(naturalHeight))) {
    return { x: 0, y: 0, w: box, h: box };
  }
  const scale = Math.min(box / naturalWidth, box / naturalHeight);
  const w = naturalWidth * scale;
  const h = naturalHeight * scale;
  return { x: (box - w) * 0.5, y: (box - h) * 0.5, w, h };
}

type Rendered = { bitmap: ImageBitmap; bytes: number; widthPt: number; heightPt: number };

/**
 * Rasterizes one building name, centred on its anchor by the caller. Lighter than a POI label
 * (it is background), a station's own name a little bolder. `null` without offscreen canvas.
 */
export async function renderBuildingLabelBitmap(opts: {
  text: string;
  preset: StylePreset;
  logo: ImageBitmap | HTMLImageElement | null;
  station: boolean;
  dpr: number;
  dark: boolean;
}): Promise<Rendered | null> {
  if (typeof createImageBitmap !== 'function' || typeof document === 'undefined') return null;
  const dpr = Math.max(1, Math.min(opts.dpr || 1, 3));
  const fontSize = opts.station ? 12.5 : 11.5;
  const font = `${opts.station ? 700 : 600} ${fontSize}px ${labelFontFamily(opts.preset)}`;
  const canvas = document.createElement('canvas');
  const ctx = canvas.getContext('2d');
  if (!ctx) return null;
  ctx.font = font;
  const [widthPt, heightPt] = buildingSpriteSize(ctx.measureText(opts.text).width, opts.logo !== null, fontSize);
  canvas.width = Math.max(1, Math.ceil(widthPt * dpr));
  canvas.height = Math.max(1, Math.ceil(heightPt * dpr));
  ctx.scale(dpr, dpr);
  let x = PAD_PT;
  if (opts.logo) {
    const srcW = 'naturalWidth' in opts.logo ? opts.logo.naturalWidth : opts.logo.width;
    const srcH = 'naturalHeight' in opts.logo ? opts.logo.naturalHeight : opts.logo.height;
    const fit = fitLogoBox(srcW, srcH, LOGO_PT);
    ctx.drawImage(opts.logo, x + fit.x, (heightPt - LOGO_PT) * 0.5 + fit.y, fit.w, fit.h);
    x += LOGO_PT + LOGO_GAP_PT;
  }
  ctx.font = font;
  ctx.textBaseline = 'middle';
  ctx.lineJoin = 'round';
  ctx.lineCap = 'round';
  ctx.lineWidth = 3.2;
  ctx.strokeStyle = opts.dark ? '#171A1F' : '#F4F4F0';
  ctx.fillStyle = opts.dark ? '#C9CED6' : opts.station ? '#2E343C' : '#5B6470';
  ctx.strokeText(opts.text, x, heightPt * 0.5);
  ctx.fillText(opts.text, x, heightPt * 0.5);
  const bitmap = await createImageBitmap(canvas);
  return { bitmap, bytes: canvas.width * canvas.height * 4, widthPt, heightPt };
}

/** A logo as `map.label_logo` returns it. */
export interface LabelLogoReply {
  logo: { path: string; mime: string; base64: string } | null;
}

let logoCacheGeneration: bigint | null = null;
const logos = new Map<string, Promise<HTMLImageElement | null>>();

/**
 * The decoded logo of a building label, cached for the active package generation: the browser
 * decodes PNG and SVG itself, so nothing is rasterized in Rust. Evicts older generations when the
 * package changes and resolves `null` when the package has none, the fetch fails, or decoding fails.
 */
export function labelLogo(generation: bigint, entry: BuildingCatalogEntry, fetch: (labelId: number) => LabelLogoReply | null): Promise<HTMLImageElement | null> {
  if (!entry.logo || typeof Image === 'undefined') return Promise.resolve(null);
  if (logoCacheGeneration !== generation) {
    logos.clear();
    logoCacheGeneration = generation;
  }
  const key = entry.logo;
  let pending = logos.get(key);
  if (!pending) {
    let logo: LabelLogoReply['logo'] = null;
    try {
      logo = fetch(entry.label_id)?.logo ?? null;
    } catch {
      logo = null;
    }
    pending = logo
      ? new Promise<HTMLImageElement | null>((resolve) => {
          const img = new Image();
          img.onload = () => resolve(img);
          img.onerror = () => resolve(null);
          img.src = `data:${logo.mime};base64,${logo.base64}`;
        })
      : Promise.resolve(null);
    logos.set(key, pending);
  }
  return pending;
}
