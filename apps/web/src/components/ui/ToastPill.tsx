import { useEffect } from 'react';
import { useApp } from '../../state/store.ts';

const AUTO_DISMISS_MS = 2200;

/**
 * Subtle floating status toast pill above the bottom sheet / chrome.
 * Announces updates via `aria-live="polite"`, supports an optional action button (e.g. 5 s Undo),
 * and auto-dismisses cleanly.
 */
export function ToastPill() {
  const toastMessage = useApp((s) => s.toastMessage);
  const clearToast = useApp((s) => s.clearToast);

  useEffect(() => {
    if (!toastMessage) return;
    const id = toastMessage.id;
    const duration = toastMessage.durationMs ?? AUTO_DISMISS_MS;
    const timer = window.setTimeout(() => clearToast(id), duration);
    return () => window.clearTimeout(timer);
  }, [toastMessage, clearToast]);

  const action = toastMessage?.action;

  return (
    <div className="sn-toast-host" aria-live="polite" aria-atomic="true">
      {toastMessage && (
        <div
          key={toastMessage.id}
          className={action ? 'sn-toast-pill sn-toast-pill--actionable' : 'sn-toast-pill'}
          role="status"
          data-testid="toast-pill"
        >
          <span className="sn-toast-pill__text">{toastMessage.text}</span>
          {action && (
            <button
              type="button"
              className="sn-toast-pill__action"
              data-testid="toast-action"
              onClick={() => {
                const id = toastMessage.id;
                action.onAction();
                clearToast(id);
              }}
            >
              {action.label}
            </button>
          )}
        </div>
      )}
    </div>
  );
}
