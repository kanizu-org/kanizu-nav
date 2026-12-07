import type { Lang, LockerBays, LockerInfo, Poi } from './types.ts';

export type LockerBaySize = 'S' | 'M' | 'L';

export interface LockerBayRow {
  size: LockerBaySize;
  bays: number;
}

export interface LockerBaysBlock {
  rows: LockerBayRow[];
  total: number;
}

/** What the Place Detail sheet shows for a locker: package facts, and in dev builds the simulated table. */
export interface LockerDetail {
  bays: LockerBaysBlock | null;
  /** Never set in a release build, whatever the POI carries. */
  demo: LockerInfo | null;
}

/** Bays by size; sizes without a bay are left out. Null when there are none. */
export function lockerBaysBlock(bays: LockerBays | undefined): LockerBaysBlock | null {
  if (!bays) return null;
  const rows = ([['S', bays.small], ['M', bays.medium], ['L', bays.large]] as const)
    .filter(([, n]) => n > 0)
    .map(([size, n]) => ({ size, bays: n }));
  return rows.length ? { rows, total: rows.reduce((sum, r) => sum + r.bays, 0) } : null;
}

export function lockerDetail(poi: Poi, isDev: boolean): LockerDetail {
  return { bays: lockerBaysBlock(poi.lockerBays), demo: isDev ? (poi.locker ?? null) : null };
}

/*
 * Labels live here rather than in `i18n/strings.json`, five languages each.
 */
type Labels = Record<Lang, string>;

export const LOCKER_BAYS_TITLE: Labels = { ja: 'ロッカー台数', en: 'Locker bays', 'zh-Hant': '寄物櫃組數', 'zh-Hans': '寄存柜组数', ko: '물품보관함 수' };
export const DEMO_DATA_LABEL: Labels = { ja: 'デモデータ', en: 'Demo data', 'zh-Hant': '示範資料', 'zh-Hans': '演示数据', ko: '데모 데이터' };
export const LOCKER_SIZE_LABEL: Record<LockerBaySize, Labels> = {
  S: { ja: '小型', en: 'Small', 'zh-Hant': '小型', 'zh-Hans': '小型', ko: '소형' },
  M: { ja: '中型', en: 'Medium', 'zh-Hant': '中型', 'zh-Hans': '中型', ko: '중형' },
  L: { ja: '大型', en: 'Large', 'zh-Hant': '大型', 'zh-Hans': '大型', ko: '대형' },
};

export function baysLabel(n: number, lang: Lang): string {
  switch (lang) {
    case 'ja':
      return `${n}台`;
    case 'en':
      return n === 1 ? '1 bay' : `${n} bays`;
    case 'zh-Hant':
      return `${n} 組`;
    case 'zh-Hans':
      return `${n} 组`;
    case 'ko':
      return `${n}대`;
  }
}

export function totalBaysLabel(n: number, lang: Lang): string {
  switch (lang) {
    case 'ja':
      return `合計 ${n}台`;
    case 'en':
      return n === 1 ? '1 bay in total' : `${n} bays in total`;
    case 'zh-Hant':
      return `共 ${n} 組`;
    case 'zh-Hans':
      return `共 ${n} 组`;
    case 'ko':
      return `총 ${n}대`;
  }
}
