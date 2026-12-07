import { toast } from 'sonner';
import { isSidecarFile, PLACE_CONTENT_COPY } from '../data/placeContent.ts';
import { pickL10n } from '../i18n/lang.ts';
import { STR } from '../i18n/strings.ts';
import {
  beginPackageLoad,
  finishPackageLoad,
  isCurrentPackageLoad,
  useApp,
  type PackageLoadTicket,
} from '../state/store.ts';
import { knzRuntime } from '../wasm/runtime.ts';

export interface DemoBundleEntry {
  file: string;
  slug: string;
  size_bytes: number;
  station_id?: string | null;
  name?: { ja: string; en: string } | null;
  floor_count?: number | null;
}

const DEMO_SLUG_RE = /^[a-z0-9][a-z0-9._-]*$/;

const errorText = (err: unknown): string => (err instanceof Error ? err.message : String(err));

async function openBlobWithTicket(
  blob: Blob,
  ticket: PackageLoadTicket,
  opts: { source: 'synthetic' | 'knznav'; bundleSlug?: string | null; silent?: boolean },
): Promise<boolean> {
  const s = useApp.getState();
  const t = (k: keyof typeof STR) => STR[k][useApp.getState().lang];
  const opened = await knzRuntime.openBlob(blob, {
    source: opts.source,
    verify: 'full',
    signal: ticket.signal,
    initialViewMode: s.viewMode,
    initialExplode: s.explode,
    initialCutawayMode: s.cutawayMode,
    positionAvailable: s.positionAvailable,
    deferMount: true,
  });
  if (!opened || !isCurrentPackageLoad(ticket.gen) || ticket.signal.aborted) {
    return false;
  }

  useApp.getState().usePackage(opened.station, opts.bundleSlug ?? null);
  // Let React commit the hydrated sheet/header before inserting <canvas> so controls are settled when interactive.
  await new Promise<void>((r) => requestAnimationFrame(() => r()));
  if (!isCurrentPackageLoad(ticket.gen) || ticket.signal.aborted) {
    return false;
  }
  knzRuntime.mountCanvas();
  if (!opts.silent) {
    toast(`${pickL10n(opened.station.meta.name, useApp.getState().lang)}${t('loaded')}`);
  }
  return true;
}

/** Open the built-in synthetic `.knznav` station through the shared Rust wasm core. */
export async function openSyntheticStation(opts?: { silent?: boolean }): Promise<boolean> {
  const ticket = beginPackageLoad();
  const t = (k: keyof typeof STR) => STR[k][useApp.getState().lang];
  try {
    const blob = await knzRuntime.fetchSyntheticBlob();
    if (!isCurrentPackageLoad(ticket.gen) || ticket.signal.aborted) return false;
    return await openBlobWithTicket(blob, ticket, {
      source: 'synthetic',
      bundleSlug: null,
      silent: opts?.silent ?? true,
    });
  } catch (err) {
    if (!isCurrentPackageLoad(ticket.gen) || ticket.signal.aborted) return false;
    console.error('[knz-web] synthetic station open failed:', err);
    if (!opts?.silent) useApp.getState().showAlert(t('loadFailed'), errorText(err));
    return false;
  } finally {
    finishPackageLoad(ticket.gen);
  }
}

/**
 * Open a `.knznav` package the user picked or dropped.
 * Nothing is uploaded: the file is streamed into Rust `KnzPackageBuilder` in this tab.
 */
export async function openPackage(file: File): Promise<boolean> {
  const ticket = beginPackageLoad();
  const t = (k: keyof typeof STR) => STR[k][useApp.getState().lang];
  try {
    return await openBlobWithTicket(file, ticket, { source: 'knznav', bundleSlug: null, silent: false });
  } catch (err) {
    if (!isCurrentPackageLoad(ticket.gen) || ticket.signal.aborted) return false;
    console.error(err);
    useApp.getState().showAlert(t('loadFailed'), errorText(err));
    return false;
  } finally {
    finishPackageLoad(ticket.gen);
  }
}

/**
 * Join a sideloaded place-content `.zip` (`stores.json` + `images/…`) to the open station.
 * The Rust core reads it in this tab and matches records by exact `poi_id`; nothing leaves the device.
 */
export async function openPlaceContent(file: File): Promise<boolean> {
  const lang = useApp.getState().lang;
  try {
    const summary = useApp.getState().loadPlaceContent(new Uint8Array(await file.arrayBuffer()));
    toast(`${summary.matched}${PLACE_CONTENT_COPY.loaded[lang]}`);
    return true;
  } catch (err) {
    console.error(err);
    toast.error(`${PLACE_CONTENT_COPY.failed[lang]}: ${err instanceof Error ? err.message : String(err)}`);
    return false;
  }
}

/** A dropped file: a sidecar `.zip` joins the open station, anything else opens as a package. */
export async function openDroppedFile(file: File): Promise<boolean> {
  if (!isSidecarFile(file)) return openPackage(file);
  try {
    const summary = useApp.getState().loadPlaceContent(new Uint8Array(await file.arrayBuffer()));
    toast(`${summary.matched}${PLACE_CONTENT_COPY.loaded[useApp.getState().lang]}`);
    return true;
  } catch (err) {
    // No `stores.json`: a package that happens to be named `.zip`.
    if (err instanceof Error && err.message.startsWith('missing_entry')) return openPackage(file);
    toast.error(`${PLACE_CONTENT_COPY.failed[useApp.getState().lang]}: ${err instanceof Error ? err.message : String(err)}`);
    return false;
  }
}

/** Download the currently loaded `.knznav` archive (used to export the synthetic fixture). */
export async function downloadCurrentPackage(stationId: string): Promise<void> {
  const blob = knzRuntime.getCurrentBlob() ?? (await knzRuntime.fetchSyntheticBlob());
  const url = URL.createObjectURL(blob);
  const a = document.createElement('a');
  a.href = url;
  a.download = `${stationId || 'synthetic-interchange'}.knznav`;
  a.click();
  setTimeout(() => URL.revokeObjectURL(url), 1000);
}

function parseBundleName(raw: unknown): { ja: string; en: string } | null {
  if (!raw || typeof raw !== 'object') return null;
  const obj = raw as Record<string, unknown>;
  const ja = typeof obj.ja === 'string' && obj.ja.trim() ? obj.ja.trim() : null;
  const en = typeof obj.en === 'string' && obj.en.trim() ? obj.en.trim() : null;
  if (!ja && !en) return null;
  return { ja: ja ?? en!, en: en ?? ja! };
}

/** Discover optional dev/preview `.knznav` bundles exposed by `/__demo-bundles/index.json`. */
export async function listDemoBundles(): Promise<DemoBundleEntry[]> {
  if (typeof fetch !== 'function') return [];
  try {
    const res = await fetch('/__demo-bundles/index.json', {
      cache: 'no-store',
      headers: { Accept: 'application/json' },
    });
    if (!res.ok) return [];
    const ct = res.headers.get('content-type') ?? '';
    if (ct && !ct.toLowerCase().includes('json')) return [];
    const data = (await res.json()) as { bundles?: unknown } | null;
    if (!data || !Array.isArray(data.bundles)) return [];
    const parsed: DemoBundleEntry[] = [];
    for (const raw of data.bundles) {
      if (!raw || typeof raw !== 'object') continue;
      const b = raw as Record<string, unknown>;
      if (typeof b.file !== 'string' || typeof b.slug !== 'string' || typeof b.size_bytes !== 'number') continue;
      if (!DEMO_SLUG_RE.test(b.slug)) continue;
      parsed.push({
        file: b.file,
        slug: b.slug,
        size_bytes: b.size_bytes,
        station_id: typeof b.station_id === 'string' ? b.station_id : null,
        name: parseBundleName(b.name),
        floor_count: typeof b.floor_count === 'number' && Number.isFinite(b.floor_count) ? b.floor_count : null,
      });
    }
    parsed.sort((a, b) => (b.floor_count ?? 0) - (a.floor_count ?? 0) || a.slug.localeCompare(b.slug));
    return parsed;
  } catch {
    return [];
  }
}

/** Fetch `/__demo-bundles/<slug>.knznav` (dev/preview only) and open it through the Rust wasm core. */
export async function openDemoBundle(slugOrFile: string, opts?: { silent?: boolean }): Promise<boolean> {
  const slug = slugOrFile.trim().replace(/\.knznav$/i, '');
  if (!DEMO_SLUG_RE.test(slug)) return false;

  const ticket = beginPackageLoad();
  const fileName = `${slug}.knznav`;
  const t = (k: keyof typeof STR) => STR[k][useApp.getState().lang];
  try {
    const res = await fetch(`/__demo-bundles/${encodeURIComponent(fileName)}`, {
      cache: 'no-store',
      signal: ticket.signal,
    });
    if (!isCurrentPackageLoad(ticket.gen) || ticket.signal.aborted) return false;
    if (!res.ok) {
      if (!opts?.silent) useApp.getState().showAlert(t('loadFailed'), fileName);
      return false;
    }
    const blob = await res.blob();
    if (!isCurrentPackageLoad(ticket.gen) || ticket.signal.aborted) return false;

    return await openBlobWithTicket(blob, ticket, {
      source: 'knznav',
      bundleSlug: slug,
      silent: opts?.silent,
    });
  } catch (err) {
    if (!isCurrentPackageLoad(ticket.gen) || ticket.signal.aborted) return false;
    if (!opts?.silent) useApp.getState().showAlert(t('loadFailed'), errorText(err));
    return false;
  } finally {
    finishPackageLoad(ticket.gen);
  }
}

export const isPackageFile = (f: File) => /\.(knznav|zip)$/i.test(f.name);
