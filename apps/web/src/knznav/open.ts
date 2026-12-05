import { toast } from 'sonner';
import { STR } from '../i18n/strings.ts';
import { useApp } from '../state/store.ts';

export interface DemoBundleEntry {
  file: string;
  slug: string;
  size_bytes: number;
}

const DEMO_SLUG_RE = /^[a-z0-9][a-z0-9._-]*$/;

/**
 * Open a `.knznav` package the user picked or dropped. The loader (unzip + glTF) is a
 * separate chunk, fetched only when someone actually loads a package. Nothing is uploaded:
 * the file is read in this tab and discarded with it.
 */
export async function openPackage(file: File): Promise<boolean> {
  const s = useApp.getState();
  const t = (k: keyof typeof STR) => STR[k][useApp.getState().locale];
  if (s.loadingPackage) return false;
  s.setLoadingPackage(true);
  try {
    const { loadKnznav } = await import('./loader.ts');
    const pkg = await loadKnznav(file);
    useApp.getState().usePackage(pkg.station, pkg.content);
    toast(`${pkg.station.meta.name[useApp.getState().locale]}${t('loaded')}`);
    if (pkg.warnings.length) console.warn('[knznav]', pkg.warnings.join('\n'));
    return true;
  } catch (err) {
    console.error(err);
    toast.error(`${t('loadFailed')}: ${err instanceof Error ? err.message : String(err)}`);
    return false;
  } finally {
    useApp.getState().setLoadingPackage(false);
  }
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
    return data.bundles.filter(
      (b): b is DemoBundleEntry =>
        !!b &&
        typeof b === 'object' &&
        typeof (b as DemoBundleEntry).file === 'string' &&
        typeof (b as DemoBundleEntry).slug === 'string' &&
        typeof (b as DemoBundleEntry).size_bytes === 'number' &&
        DEMO_SLUG_RE.test((b as DemoBundleEntry).slug),
    );
  } catch {
    return [];
  }
}

/** Fetch `/__demo-bundles/<slug>.knznav` (dev/preview only) and load it through the standard `.knznav` loader. */
export async function openDemoBundle(slugOrFile: string): Promise<boolean> {
  const slug = slugOrFile.trim().replace(/\.knznav$/i, '');
  if (!DEMO_SLUG_RE.test(slug)) return false;
  const fileName = `${slug}.knznav`;
  const t = (k: keyof typeof STR) => STR[k][useApp.getState().locale];
  try {
    const res = await fetch(`/__demo-bundles/${encodeURIComponent(fileName)}`, { cache: 'no-store' });
    if (!res.ok) {
      toast.error(`${t('loadFailed')}: ${fileName}`);
      return false;
    }
    const blob = await res.blob();
    const file = new File([blob], fileName, { type: 'application/octet-stream' });
    return await openPackage(file);
  } catch (err) {
    toast.error(`${t('loadFailed')}: ${err instanceof Error ? err.message : String(err)}`);
    return false;
  }
}

export const isPackageFile = (f: File) => /\.(knznav|zip)$/i.test(f.name);
