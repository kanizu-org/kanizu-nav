import { isDevBuild } from '../data/aboutContent.ts';

/**
 * Developer and demo chrome (ops panel, demo walk, Teleport here, elevator-outage toggle) is
 * on in Vite dev builds, and in any build opened with `?dev=1`. The opt-in is read once at
 * load, like `?lang=` and `?bundle=`, so the offline demo can still drive navigation.
 */
export function devToolsEnabled(
  search: string = typeof location !== 'undefined' ? location.search : '',
  env: { DEV?: boolean } | undefined = import.meta.env,
): boolean {
  return isDevBuild(env) || new URLSearchParams(search).get('dev') === '1';
}

export const DEV_TOOLS = devToolsEnabled();

/** Playback controls only appear when both developer tools and the setting are on. */
export function shouldShowDemoControls(stored: boolean, devTools: boolean = DEV_TOOLS): boolean {
  return devTools && stored;
}
