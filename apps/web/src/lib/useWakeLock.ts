import { useEffect } from 'react';

export interface WakeLockSentinelLike {
  released?: boolean;
  release(): Promise<void>;
  addEventListener?(type: 'release', listener: () => void): void;
  removeEventListener?(type: 'release', listener: () => void): void;
}

export interface WakeLockNavigatorLike {
  wakeLock?: {
    request(type: 'screen'): Promise<WakeLockSentinelLike>;
  };
}

export interface WakeLockDocumentLike {
  visibilityState: string;
  addEventListener(type: 'visibilitychange', listener: () => void): void;
  removeEventListener(type: 'visibilitychange', listener: () => void): void;
}

export interface WakeLockController {
  setActive(active: boolean): void;
  dispose(): void;
}

/**
 * Safe Screen Wake Lock coordinator:
 * - Requests `navigator.wakeLock.request('screen')` while active and visible.
 * - Releases cleanly on deactivation, arrival, End, or dispose (including in-flight requests).
 * - Re-acquires automatically when `document.visibilitychange` returns to `'visible'` while active.
 * - No-ops gracefully when the Wake Lock API is unsupported or rejected by the browser.
 */
export function createWakeLockController(
  nav: WakeLockNavigatorLike | undefined = typeof navigator !== 'undefined' ? (navigator as unknown as WakeLockNavigatorLike) : undefined,
  doc: WakeLockDocumentLike | undefined = typeof document !== 'undefined' ? document : undefined,
): WakeLockController {
  let active = false;
  let disposed = false;
  let sentinel: WakeLockSentinelLike | null = null;
  let requestSeq = 0;

  const onSentinelRelease = () => {
    sentinel = null;
  };

  const releaseCurrent = () => {
    requestSeq += 1;
    const current = sentinel;
    sentinel = null;
    if (current) {
      current.removeEventListener?.('release', onSentinelRelease);
      void current.release().catch(() => {
        /* already released or unsupported */
      });
    }
  };

  const acquire = () => {
    if (!active || disposed) return;
    if (sentinel && !sentinel.released) return;
    if (doc && doc.visibilityState !== 'visible') return;
    const wakeLock = nav?.wakeLock;
    if (!wakeLock || typeof wakeLock.request !== 'function') return;

    const seq = ++requestSeq;
    void wakeLock
      .request('screen')
      .then((acquired) => {
        if (disposed || !active || seq !== requestSeq) {
          void acquired.release().catch(() => {});
          return;
        }
        sentinel = acquired;
        acquired.addEventListener?.('release', onSentinelRelease);
      })
      .catch(() => {
        /* permission/low-power/hidden-tab rejection: ignore safely */
      });
  };

  const onVisibilityChange = () => {
    if (disposed) return;
    if (doc?.visibilityState === 'visible') {
      if (active) acquire();
    } else {
      releaseCurrent();
    }
  };

  doc?.addEventListener('visibilitychange', onVisibilityChange);

  return {
    setActive(next: boolean) {
      if (disposed || active === next) return;
      active = next;
      if (active) {
        acquire();
      } else {
        releaseCurrent();
      }
    },
    dispose() {
      if (disposed) return;
      disposed = true;
      active = false;
      doc?.removeEventListener('visibilitychange', onVisibilityChange);
      releaseCurrent();
    },
  };
}

/** Keeps the screen awake while `active` is true (e.g. active navigation before arrival). */
export function useWakeLock(active: boolean): void {
  useEffect(() => {
    if (!active) return;
    const ctrl = createWakeLockController();
    ctrl.setActive(true);
    return () => ctrl.dispose();
  }, [active]);
}
