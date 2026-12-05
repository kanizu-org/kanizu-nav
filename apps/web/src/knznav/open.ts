import { toast } from 'sonner';
import { STR } from '../i18n/strings.ts';
import { disposeObject } from '../scene/content.ts';
import {
  beginPackageLoad,
  finishPackageLoad,
  isCurrentPackageLoad,
  useApp,
  type PackageLoadTicket,
} from '../state/store.ts';

export interface DemoBundleEntry {
  file: string;
  slug: string;
  size_bytes: number;
  station_id?: string | null;
  name?: { ja: string; en: string } | null;
  floor_count?: number | null;
}

const DEMO_SLUG_RE = /^[a-z0-9][a-z0-9._-]*$/;

async function loadPackageWithTicket(
  file: File,
  ticket: PackageLoadTicket,
  bundleSlug: string | null = null,
  opts?: { silent?: boolean },
): Promise<boolean> {
  const t = (k: keyof typeof STR) => STR[k][useApp.getState().locale];
  const { loadKnznav } = await import('./loader.ts');
  if (!isCurrentPackageLoad(ticket.gen) || ticket.signal.aborted) return false;

  const pkg = await loadKnznav(file);
  if (!isCurrentPackageLoad(ticket.gen) || ticket.signal.aborted) {
    disposeObject(pkg.content.root);
    return false;
  }

  useApp.getState().usePackage(pkg.station, pkg.content, bundleSlug);
  if (!opts?.silent) toast(`${pkg.station.meta.name[useApp.getState().locale]}${t('loaded')}`);
  if (pkg.warnings.length) console.warn('[knznav]', pkg.warnings.join('\n'));
  return true;
}

/**
 * Open a `.knznav` package the user picked or dropped. The loader (unzip + glTF) is a
 * separate chunk, fetched only when someone actually loads a package. Nothing is uploaded:
 * the file is read in this tab and discarded with it.
 */
export async function openPackage(file: File): Promise<boolean> {
  const ticket = beginPackageLoad();
  const t = (k: keyof typeof STR) => STR[k][useApp.getState().locale];
  try {
    return await loadPackageWithTicket(file, ticket, null);
  } catch (err) {
    if (!isCurrentPackageLoad(ticket.gen) || ticket.signal.aborted) return false;
    console.error(err);
    toast.error(`${t('loadFailed')}: ${err instanceof Error ? err.message : String(err)}`);
    return false;
  } finally {
    finishPackageLoad(ticket.gen);
  }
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

/** Fetch `/__demo-bundles/<slug>.knznav` (dev/preview only) and load it through the standard `.knznav` loader. */
export async function openDemoBundle(slugOrFile: string, opts?: { silent?: boolean }): Promise<boolean> {
  const slug = slugOrFile.trim().replace(/\.knznav$/i, '');
  if (!DEMO_SLUG_RE.test(slug)) return false;

  const ticket = beginPackageLoad();
  const fileName = `${slug}.knznav`;
  const t = (k: keyof typeof STR) => STR[k][useApp.getState().locale];
  try {
    const res = await fetch(`/__demo-bundles/${encodeURIComponent(fileName)}`, {
      cache: 'no-store',
      signal: ticket.signal,
    });
    if (!isCurrentPackageLoad(ticket.gen) || ticket.signal.aborted) return false;
    if (!res.ok) {
      if (!opts?.silent) toast.error(`${t('loadFailed')}: ${fileName}`);
      return false;
    }
    const blob = await res.blob();
    if (!isCurrentPackageLoad(ticket.gen) || ticket.signal.aborted) return false;

    const file = new File([blob], fileName, { type: 'application/octet-stream' });
    return await loadPackageWithTicket(file, ticket, slug, opts);
  } catch (err) {
    if (!isCurrentPackageLoad(ticket.gen) || ticket.signal.aborted) return false;
    if (!opts?.silent) toast.error(`${t('loadFailed')}: ${err instanceof Error ? err.message : String(err)}`);
    return false;
  } finally {
    finishPackageLoad(ticket.gen);
  }
}

export const isPackageFile = (f: File) => /\.(knznav|zip)$/i.test(f.name);
