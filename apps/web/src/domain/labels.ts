import { pickL10n } from '../i18n/lang.ts';
import type { Lang, Poi } from './types.ts';

/** What a marker or a route summary calls a place: short, because a sheet carries the full name. */
export function markerLabel(p: Poi, lang: Lang): string {
  const locale = lang === 'ja' ? 'ja' : 'en';
  if (p.category === 'platform') {
    const m = locale === 'ja' ? /(\d+番線)/.exec(p.name.ja) : lang === 'en' ? /(Track \d+)/.exec(p.name.en) : null;
    if (m) return m[1];
  }
  if (p.category === 'elevator' && p.connectorId) return p.connectorId;
  if (p.category === 'restroom' || (p.category === 'locker' && !p.counter)) return pickL10n(p.kind, lang);
  if (p.counter) return locale === 'ja' ? 'クローク' : 'Cloak';
  return pickL10n(p.name, lang).split(/[（(—]/)[0].trim();
}

/** Full-width characters take one cell on a map label, Latin letters and digits about half. */
const cell = (ch: string) => (ch.charCodeAt(0) > 0x2e7f ? 1 : 0.5);

/**
 * Cap a map label at `max` full-width cells (12 Japanese characters by default) and end
 * it with an ellipsis, so one long tenant name can never push its neighbours off the map.
 */
export function capLabel(text: string, max = 12): string {
  let used = 0;
  let out = '';
  for (const ch of text) {
    used += cell(ch);
    if (used > max) return `${out.trimEnd()}…`;
    out += ch;
  }
  return text;
}
