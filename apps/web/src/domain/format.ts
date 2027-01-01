import { clock as appClock } from '../lib/clock.ts';
import { formatStr, STR } from '../i18n/strings.ts';
import type { Hours, L10n, Lang, LockerInfo, LockerRow, Poi } from './types.ts';
import { WALK_SPEED_MPS } from './types.ts';

export function walkMinutes(costM: number): number {
  return Math.max(1, Math.round(costM / WALK_SPEED_MPS / 60));
}

export function formatWalk(costM: number, lang: Lang): string {
  if (!Number.isFinite(costM)) return '—';
  const sec = costM / WALK_SPEED_MPS;
  if (sec < 40) return STR.lessThanMin[lang];
  const m = Math.round(sec / 60) || 1;
  return formatStr('formatMinutes', lang, { m });
}

export function formatMetres(m: number): string {
  if (m < 10) return `${Math.max(1, Math.round(m))} m`;
  if (m < 100) return `${Math.round(m / 5) * 5} m`;
  return `${Math.round(m / 10) * 10} m`;
}

const toMinutes = (hhmm: string) => {
  const [h, m] = hhmm.split(':').map(Number);
  return h * 60 + m;
};

/** "25:00" style closings are shown the way station signage does: 翌1:00 / 1:00 (+1). */
export function clock(hhmm: string, lang: Lang): string {
  const [h, m] = hhmm.split(':').map(Number);
  const mm = String(m).padStart(2, '0');
  if (h >= 24) return formatStr('formatNextDayClock', lang, { hhmm: `${h - 24}:${mm}` });
  return `${h}:${mm}`;
}

export interface OpenState {
  open: boolean;
  allDay: boolean;
  label: L10n;
}

export function openState(hours: Hours | undefined, now = new Date(appClock.now())): OpenState | null {
  if (!hours) return null;
  if (hours.allDay) return { open: true, allDay: true, label: STR.firstToLast };
  let t = now.getHours() * 60 + now.getMinutes();
  const open = toMinutes(hours.open);
  const close = toMinutes(hours.close);
  if (close > 24 * 60 && t < close - 24 * 60) t += 24 * 60;
  const isOpen = t >= open && t < close;
  const key = isOpen ? 'openUntilLabel' : 'closedOpensLabel';
  const targetTime = isOpen ? hours.close : hours.open;
  return {
    open: isOpen,
    allDay: false,
    label: {
      ja: formatStr(key, 'ja', { hhmm: clock(targetTime, 'ja') }),
      en: formatStr(key, 'en', { hhmm: clock(targetTime, 'en') }),
      'zh-Hant': formatStr(key, 'zh-Hant', { hhmm: clock(targetTime, 'zh-Hant') }),
      'zh-Hans': formatStr(key, 'zh-Hans', { hhmm: clock(targetTime, 'zh-Hans') }),
      ko: formatStr(key, 'ko', { hhmm: clock(targetTime, 'ko') }),
    },
  };
}

export function lockerFree(l: LockerInfo | undefined): number | null {
  if (!l) return null;
  let known = false;
  let sum = 0;
  for (const r of l.rows) {
    if (r.free != null) {
      known = true;
      sum += r.free;
    }
  }
  return known ? sum : null;
}

/** One locker size at a glance: plenty, a few left (a quarter or less), none, or no live count. */
export type LockerMark = 'ok' | 'few' | 'full' | 'unknown';

export function lockerMark(row: Pick<LockerRow, 'free' | 'total'>, held = 0): LockerMark {
  if (row.free == null) return 'unknown';
  const free = Math.max(0, row.free - held);
  if (free === 0) return 'full';
  return free / row.total <= 0.25 ? 'few' : 'ok';
}

export function zoneLabel(poi: Pick<Poi, 'zone'>): L10n {
  return poi.zone === 'paid' ? STR.paid : STR.unpaid;
}

export function yen(n: number): string {
  return `¥${n.toLocaleString('en-US')}`;
}
