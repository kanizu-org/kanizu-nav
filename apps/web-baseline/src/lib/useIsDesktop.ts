import { useSyncExternalStore } from 'react';

/** The desktop layout (floating card + side panel) starts where a 360 px panel leaves the map room. */
export const DESKTOP_QUERY = '(min-width: 900px)';
const query = typeof window !== 'undefined' ? window.matchMedia(DESKTOP_QUERY) : null;

export function useIsDesktop(): boolean {
  return useSyncExternalStore(
    (cb) => {
      query?.addEventListener('change', cb);
      return () => query?.removeEventListener('change', cb);
    },
    () => query?.matches ?? false,
    () => false,
  );
}
