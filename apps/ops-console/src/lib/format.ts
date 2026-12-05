/** Display formatting. Times are shown in the operator's own time zone. */

import type { Lang } from './strings';

export function shortHash(hash: string, head = 8, tail = 4): string {
  return hash.length > head + tail + 1 ? `${hash.slice(0, head)}…${tail > 0 ? hash.slice(-tail) : ''}` : hash;
}

export function bytes(size: number): string {
  if (size < 1024) return `${size} B`;
  if (size < 1024 * 1024) return `${(size / 1024).toFixed(1)} KiB`;
  return `${(size / 1024 / 1024).toFixed(1)} MiB`;
}

const UNITS: Record<Lang, { s: string; min: string; h: string; d: string; gap: string }> = {
  en: { s: ' s', min: ' min', h: ' h', d: ' d', gap: ' ' },
  ja: { s: '秒', min: '分', h: '時間', d: '日', gap: '' },
};

/** A duration: `28 s`, `5 h 59 min`; `28秒`, `5時間59分`. */
export function span(ms: number, lang: Lang): string {
  const unit = UNITS[lang];
  const seconds = Math.max(0, Math.round(ms / 1000));
  if (seconds < 60) return `${seconds}${unit.s}`;
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${minutes}${unit.min}`;
  const hours = Math.floor(minutes / 60);
  if (hours < 48) return minutes % 60 === 0 ? `${hours}${unit.h}` : `${hours}${unit.h}${unit.gap}${minutes % 60}${unit.min}`;
  return `${Math.floor(hours / 24)}${unit.d}`;
}

/** How long ago: `28 s ago`, `28秒前`. */
export function ago(at: number | null | undefined, now: number, lang: Lang): string {
  if (at == null) return '—';
  if (now - at < 5_000) return lang === 'ja' ? 'たった今' : 'just now';
  return lang === 'ja' ? `${span(now - at, lang)}前` : `${span(now - at, lang)} ago`;
}

/** A TTL in seconds: `30 min`, `6 h`. */
export function ttl(seconds: number, lang: Lang): string {
  return span(seconds * 1000, lang);
}

/** `2030-01-01 08:55:03` */
export function stamp(at: number): string {
  return new Date(at).toLocaleString('sv-SE');
}

/** `08:55:03` */
export function clock(at: number): string {
  return new Date(at).toLocaleTimeString('sv-SE');
}

/** `08:55` */
export function hourMinute(at: number): string {
  return clock(at).slice(0, 5);
}

export function day(at: number, lang: Lang): string {
  return new Date(at).toLocaleDateString(lang === 'ja' ? 'ja-JP' : 'en-GB', { weekday: 'short', day: 'numeric', month: 'short', year: 'numeric' });
}

/** A signed quantity with a real minus sign: `+0.152`, `−0.019`. */
export function signed(value: number, digits = 3): string {
  const text = Math.abs(value).toFixed(digits);
  return `${value < 0 && Number(text) !== 0 ? '−' : '+'}${text}`;
}

export function metres(value: number, digits = 3): string {
  return `${value.toFixed(digits)} m`;
}
