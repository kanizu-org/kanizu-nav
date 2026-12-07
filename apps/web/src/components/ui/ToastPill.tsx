import { useEffect } from 'react';
import { useApp } from '../../state/store.ts';

const AUTO_DISMISS_MS = 2200;

/**
 * Subtle floating status toast pill above the bottom sheet / chrome.
 * Announces updates via `aria-live="polite"` and auto-dismisses cleanly.
 */
export function ToastPill() {
  const toastMessage = useApp((s) => s.toastMessage);
  const clearToast = useApp((s) => s.clearToast);

  useEffect(() => {
    if (!toastMessage) return;
    const id = toastMessage.id;
    const timer = window.setTimeout(() => clearToast(id), AUTO_DISMISS_MS);
    return () => window.clearTimeout(timer);
  }, [toastMessage, clearToast]);

  return (
    <div className="sn-toast-host" aria-live="polite" aria-atomic="true">
      {toastMessage && (
        <div key={toastMessage.id} className="sn-toast-pill" role="status" data-testid="toast-pill">
          {toastMessage.text}
        </div>
      )}
    </div>
  );
}
