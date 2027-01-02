import { useEffect, useSyncExternalStore, type ComponentType, type ReactNode } from 'react';
import { toast } from 'sonner';
import { STR } from '../i18n/strings.ts';
import { useApp } from '../state/store.ts';

const RETRY_MS = 3000;

/** A code-split module: fetched once, readable synchronously from then on. */
export interface Chunk<M> {
  /** Start the download (hover, focus, idle). Safe to call again; a failed download can be retried. */
  preload(): Promise<unknown>;
  peek(): M | undefined;
  subscribe(listener: () => void): () => void;
}

export function chunk<M>(load: () => Promise<M>): Chunk<M> {
  let loaded: M | undefined;
  let pending: Promise<unknown> | undefined;
  const listeners = new Set<() => void>();
  return {
    preload() {
      pending ??= load().then(
        (m) => {
          loaded = m;
          for (const listener of listeners) listener();
        },
        (error: unknown) => {
          pending = undefined;
          throw error;
        },
      );
      return pending;
    },
    peek: () => loaded,
    subscribe(listener) {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
  };
}

const always = () => true;

/**
 * One component of a chunk. Once the chunk is in memory it mounts in the same commit, like a static import.
 *
 * Not `React.lazy`: that suspends for a tick even when the chunk is already here, holds a fallback for
 * 300 ms, and remembers a failed download for good. Underground, a download that fails has to be retried.
 *
 * `useWanted` says when the component has something to show. Until then a missing chunk renders nothing and
 * is not fetched, and a loaded one stays mounted, so drawers and dialogs keep their open and close motion.
 */
export function lazyPart<M, P extends object>(
  source: Chunk<M>,
  pick: (m: M) => ComponentType<P>,
  { fallback = null, useWanted = always }: { fallback?: ReactNode; useWanted?: () => boolean } = {},
): ComponentType<P> {
  return function LazyPart(props: P) {
    const loaded = useSyncExternalStore(source.subscribe, source.peek);
    const wanted = useWanted();
    const missing = wanted && !loaded;

    useEffect(() => {
      if (!missing) return;
      let timer: number | undefined;
      let live = true;
      const attempt = () => {
        source.preload().catch((error: unknown) => {
          if (!live) return;
          console.warn('[sta-navi] screen failed to load, retrying:', error);
          const { lang } = useApp.getState();
          toast(STR.loadFailed[lang], {
            id: 'chunk-failed',
            action: { label: STR.reloadPage[lang], onClick: () => location.reload() },
          });
          timer = window.setTimeout(attempt, RETRY_MS);
        });
      };
      attempt();
      return () => {
        live = false;
        window.clearTimeout(timer);
      };
    }, [missing]);

    if (!loaded) return wanted ? fallback : null;
    const Part = pick(loaded);
    return <Part {...props} />;
  };
}

/** Spread on a control (or a group of them) whose next screen lives in `source`: hover, touch-down and focus start the download. */
export function prefetchOnIntent(source: Chunk<unknown>) {
  const start = () => void source.preload().catch(() => undefined);
  return { onPointerEnter: start, onFocus: start };
}

/** Run `tasks` one at a time in idle moments after the page has loaded. Does nothing when the user asked to save data. */
export function whenIdle(tasks: (() => Promise<unknown>)[]): void {
  const connection = (navigator as Navigator & { connection?: { saveData?: boolean } }).connection;
  if (connection?.saveData) return;
  const queue = [...tasks];
  const next = () => {
    const task = queue.shift();
    // A failed prefetch is not an error: the screen that needs it asks again.
    if (task) void task().catch(() => undefined).then(schedule);
  };
  const schedule = () => {
    if (typeof requestIdleCallback === 'function') requestIdleCallback(next, { timeout: 2000 });
    else setTimeout(next, 200);
  };
  if (document.readyState === 'complete') schedule();
  else window.addEventListener('load', schedule, { once: true });
}
