import { useSyncExternalStore } from 'react';
import { useT } from '../../i18n/index.ts';
import type { StrKey } from '../../i18n/strings.ts';
import { knzRuntime, type MapStopError } from '../../wasm/runtime.ts';
import { Button } from '../ui/Button.tsx';

export function mapErrorCopyKeys(error: MapStopError): { title: StrKey; body: StrKey } {
  return error.kind === 'build'
    ? { title: 'loadFailed', body: 'mapBuildFailedBody' }
    : { title: 'mapStopped', body: 'mapGpuLostBody' };
}

/**
 * Overlay shown when the map stops because 3D floor loading failed or GPU recovery
 * failed twice, giving the user a clear message and a button to reload the page.
 */
export function MapErrorOverlay() {
  const { t, lang } = useT();
  const error = useSyncExternalStore(
    (cb) => knzRuntime.subscribeMapError(() => cb()),
    () => knzRuntime.getMapError(),
    () => null,
  );
  if (!error) return null;

  const keys = mapErrorCopyKeys(error);
  return (
    <div
      className="sn-loading-overlay"
      role="alertdialog"
      aria-modal="true"
      aria-labelledby="sn-map-error-title"
      aria-describedby="sn-map-error-body"
      data-testid="map-error-overlay"
      data-error-kind={error.kind}
    >
      <div className="sn-modal-card sn-modal-card--compact" lang={lang}>
        <h2 id="sn-map-error-title" className="sn-h1 m-0">
          {t(keys.title)}
        </h2>
        <p id="sn-map-error-body" className="sn-sub m-0 mt-2">
          {t(keys.body)}
        </p>
        <div className="mt-5">
          <Button variant="primary" block onClick={() => window.location.reload()}>
            {t('reloadPage')}
          </Button>
        </div>
      </div>
    </div>
  );
}
