/**
 * Rich place content from a sideloaded sidecar `.zip` (`stores.json` + `images/…`).
 *
 * The Rust core reads the archive and joins every record to the loaded package by exact
 * `poi_id` (`KnzSession.loadSidecar` + `content.summary`); this module only types what it
 * returns and turns it into the `StoreProfile` the detail sheet and result cards render.
 * Fields without data are absent, and nothing here invents a placeholder.
 */
import type { Lang } from '../domain/types.ts';
import { resolveHeroImageUrl, safeHttpsUrl, type StoreProfile } from './storePages.ts';

/** Service badges the core recognises, in display order (`knz_core::content::BADGES`). */
export const CONTENT_BADGES = ['wifi', 'ic_card', 'cashless', 'tax_free', 'takeout', 'seating', 'power', 'wheelchair', 'stroller'] as const;
export type ContentBadge = (typeof CONTENT_BADGES)[number];

/** One `content.summary` record: text already resolved for the requested language. */
export interface ContentRecord {
  poi_id: string;
  summary?: string;
  description?: string;
  hours?: string;
  hero_image?: string;
  phone?: string;
  url?: string;
  badges: ContentBadge[];
}

export interface ContentSummary {
  loaded: boolean;
  matched: number;
  unmatched: number;
  rejected_images: number;
  records: ContentRecord[];
}

type Labels = Record<Lang, string>;

export const BADGE_LABEL: Record<ContentBadge, Labels> = {
  wifi: { ja: 'Wi-Fi', en: 'Wi-Fi', 'zh-Hant': 'Wi-Fi', 'zh-Hans': 'Wi-Fi', ko: 'Wi-Fi' },
  ic_card: { ja: '交通系IC', en: 'Transit IC', 'zh-Hant': '交通IC卡', 'zh-Hans': '交通IC卡', ko: '교통 IC카드' },
  cashless: { ja: 'キャッシュレス', en: 'Cashless', 'zh-Hant': '無現金支付', 'zh-Hans': '无现金支付', ko: '캐시리스' },
  tax_free: { ja: '免税', en: 'Tax-free', 'zh-Hant': '免稅', 'zh-Hans': '免税', ko: '면세' },
  takeout: { ja: 'テイクアウト', en: 'Takeout', 'zh-Hant': '外帶', 'zh-Hans': '外带', ko: '테이크아웃' },
  seating: { ja: '席あり', en: 'Seating', 'zh-Hant': '有座位', 'zh-Hans': '有座位', ko: '좌석 있음' },
  power: { ja: '電源あり', en: 'Power outlets', 'zh-Hant': '有插座', 'zh-Hans': '有插座', ko: '콘센트' },
  wheelchair: { ja: '車いす可', en: 'Wheelchair access', 'zh-Hant': '輪椅可通行', 'zh-Hans': '轮椅可通行', ko: '휠체어 이용 가능' },
  stroller: { ja: 'ベビーカー可', en: 'Stroller friendly', 'zh-Hant': '嬰兒車可通行', 'zh-Hans': '婴儿车可通行', ko: '유모차 이용 가능' },
};

/** Copy for the sidecar import, self-contained so the shared string table stays untouched. */
export const PLACE_CONTENT_COPY = {
  section: { ja: '店舗情報', en: 'Place content', 'zh-Hant': '店鋪資訊', 'zh-Hans': '店铺信息', ko: '매장 정보' },
  load: { ja: '店舗情報 (.zip) を読み込む', en: 'Load place content (.zip)', 'zh-Hant': '載入店鋪資訊 (.zip)', 'zh-Hans': '加载店铺信息 (.zip)', ko: '매장 정보(.zip) 불러오기' },
  loaded: { ja: '件の店舗情報を読み込みました', en: ' places with rich content', 'zh-Hant': ' 個地點已載入店鋪資訊', 'zh-Hans': ' 个地点已加载店铺信息', ko: '곳의 매장 정보를 불러왔습니다' },
  loadedOne: { ja: '件の店舗情報を読み込みました', en: ' place with rich content', 'zh-Hant': ' 個地點已載入店鋪資訊', 'zh-Hans': ' 个地点已加载店铺信息', ko: '곳의 매장 정보를 불러왔습니다' },
  failed: { ja: '店舗情報を読み込めませんでした', en: 'Could not load place content', 'zh-Hant': '無法載入店鋪資訊', 'zh-Hans': '无法加载店铺信息', ko: '매장 정보를 불러올 수 없습니다' },
  clear: { ja: '店舗情報を外す', en: 'Remove place content', 'zh-Hant': '移除店鋪資訊', 'zh-Hans': '移除店铺信息', ko: '매장 정보 제거' },
  call: { ja: '電話', en: 'Call', 'zh-Hant': '電話', 'zh-Hans': '电话', ko: '전화' },
  website: { ja: 'ウェブサイト', en: 'Website', 'zh-Hant': '網站', 'zh-Hans': '网站', ko: '웹사이트' },
} satisfies Record<string, Labels>;

/** `"1 place with rich content"` / `"N places with rich content"` in `lang`. */
export const loadedText = (matched: number, lang: Lang): string =>
  `${matched}${(matched === 1 ? PLACE_CONTENT_COPY.loadedOne : PLACE_CONTENT_COPY.loaded)[lang]}`;

/** The largest sidecar accepted, as `knz_core::content::MAX_SIDECAR_BYTES`; checked before the file is read. */
export const MAX_SIDECAR_BYTES = 128 * 1024 * 1024;

/** Search rows asked of the core while a badge filter is on, so badge matches past the usual 200 are not cut. */
export const BADGE_SEARCH_LIMIT = 10_000;

export const isContentBadge = (id: string): id is ContentBadge => (CONTENT_BADGES as readonly string[]).includes(id);

/** A sidecar `.zip`: anything zipped that is not a `.knznav`. */
export const isSidecarFile = (f: { name: string }) => /\.zip$/i.test(f.name) && !/\.knznav$/i.test(f.name);

/** `phone` reduced to what a `tel:` link dials (digits and `+`), or `undefined` when nothing is left. */
export function dialablePhone(phone?: string | null): string | undefined {
  const dial = phone?.replace(/[^\d+]/g, '') ?? '';
  return /\d/.test(dial) ? dial : undefined;
}

/** The detail sheet / card model for one core record. Names stay the package's own. */
export function recordToStoreProfile(record: ContentRecord): StoreProfile {
  return {
    poi_id: record.poi_id,
    sidecar_hero: Boolean(record.hero_image),
    hours: record.hours,
    summary: record.summary,
    description: record.description,
    phone: dialablePhone(record.phone) ? record.phone : undefined,
    url: safeHttpsUrl(record.url)?.href,
    badges: record.badges.filter(isContentBadge),
  };
}

/** Badges present among the station's records, in display order: the chips worth showing. */
export function presentBadges(profiles: readonly StoreProfile[]): ContentBadge[] {
  const seen = new Set<string>();
  for (const p of profiles) for (const b of p.badges ?? []) seen.add(b);
  return CONTENT_BADGES.filter((b) => seen.has(b));
}

/** `poi_id → badges` for the result filter. */
export function badgeIndex(profiles: readonly StoreProfile[]): Map<string, readonly ContentBadge[]> {
  const out = new Map<string, readonly ContentBadge[]>();
  for (const p of profiles) if (p.badges?.length) out.set(p.poi_id, p.badges);
  return out;
}

/** Which rich sections a POI gets: every one strictly conditional on its data. */
export interface StoreSections {
  hero: boolean;
  summary: boolean;
  description: boolean;
  hours: boolean;
  badges: boolean;
  contact: boolean;
}

export function storeSections(store: StoreProfile | undefined): StoreSections {
  return {
    hero: Boolean(store?.sidecar_hero || resolveHeroImageUrl(store?.hero_image)),
    summary: Boolean(store?.summary),
    description: Boolean(store?.description || store?.description_ja || store?.description_en),
    hours: Boolean(store?.hours),
    badges: Boolean(store?.badges?.length || store?.tags?.length),
    contact: Boolean(dialablePhone(store?.phone) || safeHttpsUrl(store?.url)),
  };
}
