import { STR } from '../i18n/strings.ts';
import { useApp } from '../state/store.ts';

/**
 * Open a `.knznav` package the user picked or dropped. The loader (unzip + glTF) is a
 * separate chunk, fetched only when someone actually loads a package. Nothing is uploaded:
 * the file is read in this tab and discarded with it.
 */
export async function openPackage(file: File) {
  const s = useApp.getState();
  const t = (k: keyof typeof STR) => STR[k][useApp.getState().locale];
  if (s.loadingPackage) return;
  s.setLoadingPackage(true);
  try {
    const { loadKnznav } = await import('./loader.ts');
    const pkg = await loadKnznav(file);
    useApp.getState().usePackage(pkg.station, pkg.content);
    useApp.getState().showToast(`${pkg.station.meta.name[useApp.getState().locale]}${t('loaded')}`);
    if (pkg.warnings.length) console.warn('[knznav]', pkg.warnings.join('\n'));
  } catch (err) {
    console.warn('[knznav]', err);
    useApp.getState().showToast(`${t('loadFailed')}: ${err instanceof Error ? err.message : String(err)}`);
  } finally {
    useApp.getState().setLoadingPackage(false);
  }
}

export const isPackageFile = (f: File) => /\.(knznav|zip)$/i.test(f.name);
