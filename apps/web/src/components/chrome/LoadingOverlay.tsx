import { useT } from '../../i18n/index.ts';
import { useApp } from '../../state/store.ts';

/**
 * Clean translucent blocking loading overlay shown while a station package is loading
 * or switching so taps cannot race an incomplete load.
 */
export function LoadingOverlay() {
  const { t } = useT();
  const loading = useApp((s) => s.loadingPackage);
  if (!loading) return null;

  return (
    <div
      className="sn-loading-overlay"
      role="status"
      aria-live="polite"
      aria-busy="true"
      data-testid="loading-overlay"
    >
      <div className="sn-loading-card sn-material">
        <span className="sn-loading-spinner" aria-hidden="true" />
        <span className="sn-loading-text">{t('loadingStation')}</span>
      </div>
    </div>
  );
}
