import type { IconName } from '../icons/Icon.tsx';
import type { L10n, Poi } from './types.ts';

/**
 * The category browser's taxonomy and the map's colour coding.
 *
 * A chip is a *question about a place* ("is this somewhere to get coffee?"), so one place
 * can answer to several chips. The colour class is the opposite: exactly one per place,
 * because it is what the pin looks like on the map.
 */

/** One of the design system's spot colour families. */
export type SpotClass = 'restaurant' | 'shop' | 'service' | 'facility' | 'private' | 'priority' | 'traffic' | 'other';

export const SPOT_COLOR: Record<SpotClass, { fg: string; bg: string }> = {
  restaurant: { fg: 'var(--spot-restaurant)', bg: 'var(--p-light-orange-100)' },
  shop: { fg: 'var(--spot-shop)', bg: 'var(--p-light-orange-100)' },
  service: { fg: 'var(--spot-service)', bg: 'var(--spot-other-bg)' },
  facility: { fg: 'var(--spot-facility)', bg: 'var(--spot-facility-bg)' },
  private: { fg: 'var(--spot-private-facility)', bg: 'var(--spot-private-facility-bg)' },
  priority: { fg: 'var(--spot-priority-facility)', bg: 'var(--spot-priority-facility-bg)' },
  traffic: { fg: 'var(--spot-traffic)', bg: 'var(--spot-traffic-bg)' },
  other: { fg: 'var(--spot-other)', bg: 'var(--spot-other-bg)' },
};

const kind = (p: Poi, re: RegExp) => re.test(p.kind.en);
const named = (p: Poi, re: RegExp) => re.test(p.name.ja) || re.test(p.name.en);
const tagged = (p: Poi, re: RegExp) => (p.tags ?? []).some((t) => re.test(t.en));

export function spotClass(p: Poi): SpotClass {
  switch (p.category) {
    case 'food':
      return kind(p, /Bento|Deli|Bakery/) ? 'shop' : 'restaurant';
    case 'shop':
      return kind(p, /Pharmacy/) ? 'service' : 'shop';
    case 'restroom':
      return 'facility';
    case 'locker':
      return 'private';
    case 'gate':
    case 'platform':
      return 'traffic';
    case 'info':
      return kind(p, /Waiting/) || named(p, /案内所/) ? 'facility' : 'traffic';
    case 'elevator':
      return 'facility';
    case 'exit':
      return 'other';
  }
}

export function spotIcon(p: Poi): IconName {
  switch (p.category) {
    case 'food':
      if (kind(p, /Cafe/)) return 'cat_cafe';
      if (kind(p, /Bento|Deli|Bakery/)) return 'cat_takeout';
      return 'cat_restaurant';
    case 'shop':
      if (kind(p, /Book/)) return 'cat_book';
      if (kind(p, /Pharmacy/)) return 'cat_drugstore';
      if (kind(p, /Sweets/)) return 'cat_gift';
      if (kind(p, /Station shop/)) return 'cat_convenience';
      return 'cat_shop';
    case 'restroom':
      return 'cat_toilet';
    case 'locker':
      return 'cat_locker';
    case 'gate':
      return 'cat_gate';
    case 'platform':
      return 'cat_train';
    case 'info':
      if (kind(p, /Waiting/)) return 'cat_waiting';
      if (kind(p, /Bus/)) return 'cat_bus';
      if (named(p, /きっぷ/)) return 'cat_ticket';
      return 'cat_information';
    case 'elevator':
      return 'elevator';
    case 'exit':
      return 'cat_exit';
  }
}

export type ChipKey = string;

export interface Chip {
  key: ChipKey;
  label: L10n;
  match(p: Poi): boolean;
}

export interface ChipGroup {
  key: string;
  title: L10n;
  chips: Chip[];
}

const l = (ja: string, en: string): L10n => ({ ja, en });
const none = () => false;

const food = (p: Poi) => p.category === 'food';
const shop = (p: Poi) => p.category === 'shop';
const washoku = (p: Poi) => food(p) && named(p, /そば|おむすび|駅弁|和/) && !named(p, /中華/);
const chinese = (p: Poi) => food(p) && named(p, /中華|ラーメン/);
const cafe = (p: Poi) => food(p) && kind(p, /Cafe/);
const western = (p: Poi) => food(p) && kind(p, /Bakery/);
const takeout = (p: Poi) => (food(p) || shop(p)) && (tagged(p, /Takeout/) || kind(p, /Bento|Deli|Bakery/));
const souvenir = (p: Poi) => kind(p, /Bento|Sweets/) || tagged(p, /Gifts/);

/** The groups, in the order the category list shows them. */
export const CHIP_GROUPS: ChipGroup[] = [
  {
    key: 'food',
    title: l('飲食店', 'Food & drink'),
    chips: [
      { key: 'washoku', label: l('和食', 'Japanese'), match: washoku },
      { key: 'western', label: l('洋食', 'Western'), match: western },
      { key: 'chinese', label: l('中華・エスニック', 'Chinese & Asian'), match: chinese },
      { key: 'cafe', label: l('カフェ', 'Cafe'), match: cafe },
      { key: 'bar', label: l('居酒屋・バー', 'Bar & izakaya'), match: none },
      { key: 'food-other', label: l('その他', 'Other'), match: (p) => food(p) && !washoku(p) && !western(p) && !chinese(p) && !cafe(p) },
      { key: 'food-all', label: l('すべての飲食店', 'All food & drink'), match: food },
    ],
  },
  {
    key: 'shop',
    title: l('ショップ・サービス', 'Shops & services'),
    chips: [
      { key: 'takeout', label: l('テイクアウト', 'Takeout'), match: takeout },
      { key: 'souvenir', label: l('お土産・弁当', 'Gifts & bento'), match: souvenir },
      { key: 'convenience', label: l('コンビニ', 'Convenience'), match: (p) => kind(p, /Station shop/) },
      { key: 'drugstore', label: l('ドラッグストア', 'Pharmacy'), match: (p) => kind(p, /Pharmacy/) },
      { key: 'fashion', label: l('ファッション・雑貨', 'Fashion & goods'), match: none },
      { key: 'books', label: l('書店・文房具', 'Books & stationery'), match: (p) => kind(p, /Book/) },
      { key: 'clinic', label: l('クリニック', 'Clinic'), match: none },
      { key: 'beauty', label: l('ビューティー', 'Beauty'), match: none },
      { key: 'shop-other', label: l('その他', 'Other'), match: (p) => shop(p) && !kind(p, /Station shop|Pharmacy|Book|Sweets/) },
    ],
  },
  {
    key: 'facility',
    title: l('駅施設', 'Station facilities'),
    chips: [
      { key: 'toilet', label: l('トイレ', 'Restrooms'), match: (p) => p.category === 'restroom' },
      { key: 'baby', label: l('ベビールーム', 'Baby room'), match: (p) => !!p.restroom?.diaper },
      { key: 'locker', label: l('ロッカー', 'Lockers'), match: (p) => p.category === 'locker' },
      { key: 'battery', label: l('モバイルバッテリー', 'Battery rental'), match: none },
      { key: 'waiting', label: l('待合室', 'Waiting room'), match: (p) => kind(p, /[Ww]aiting/) },
      { key: 'booth', label: l('個室ブース', 'Work booth'), match: none },
      { key: 'atm', label: l('ATM', 'ATM'), match: none },
      { key: 'info', label: l('案内所', 'Information'), match: (p) => named(p, /案内所/) },
      { key: 'lost', label: l('忘れ物センター', 'Lost & found'), match: none },
      { key: 'elevator', label: l('エレベーター', 'Elevators'), match: (p) => p.category === 'elevator' },
      { key: 'aed', label: l('AED', 'AED'), match: none },
      { key: 'smoking', label: l('喫煙所', 'Smoking area'), match: none },
      { key: 'wifi', label: l('Wi-Fiスポット', 'Wi-Fi spot'), match: (p) => tagged(p, /Wi-Fi/) },
      { key: 'hazard', label: l('防災関連・避難所', 'Emergency & shelter'), match: none },
    ],
  },
  {
    key: 'rail',
    title: l('鉄道', 'Railway'),
    chips: [
      { key: 'gate', label: l('改札', 'Ticket gates'), match: (p) => p.category === 'gate' },
      { key: 'ticket', label: l('きっぷうりば', 'Tickets'), match: (p) => p.category === 'info' && named(p, /きっぷ/) && !kind(p, /Bus/) },
      { key: 'fare', label: l('精算機', 'Fare adjustment'), match: none },
      { key: 'platform', label: l('ホーム', 'Platforms'), match: (p) => p.category === 'platform' },
    ],
  },
  {
    key: 'transit',
    title: l('その他交通機関', 'Other transport'),
    chips: [
      { key: 'bus', label: l('バス停留所・ターミナル', 'Bus stops & terminal'), match: (p) => kind(p, /Bus/) || named(p, /バスターミナル/) },
      { key: 'bus-ticket', label: l('バスきっぷうりば', 'Bus tickets'), match: (p) => kind(p, /Bus tickets/) },
      { key: 'taxi', label: l('タクシー乗り場', 'Taxi stand'), match: none },
      { key: 'parking', label: l('駐車場・EV充電器', 'Parking & EV charging'), match: none },
    ],
  },
];

/** Chips with a meaning of their own: saved places, and the sights around the station. */
export const MYSPOT_CHIP: Chip = { key: 'myspot', label: l('マイスポット', 'My Spots'), match: none };
export const SIGHTS_CHIP: Chip = { key: 'sights', label: l('駅周辺の見どころ', 'Around the station'), match: (p) => p.category === 'exit' || !!p.outsideStation };

const ALL_CHIPS = new Map<ChipKey, Chip>([MYSPOT_CHIP, SIGHTS_CHIP, ...CHIP_GROUPS.flatMap((g) => g.chips)].map((c) => [c.key, c]));

export const chipOf = (key: ChipKey | null): Chip | null => (key ? (ALL_CHIPS.get(key) ?? null) : null);

/** The quick links under the search field, in the order the header shows them. */
export const QUICK_CHIPS: ChipKey[] = ['toilet', 'locker', 'ticket', 'info', 'souvenir', 'convenience', 'cafe', 'takeout', 'gate'];
export const QUICK_CHIPS_PC: ChipKey[] = ['toilet', 'locker', 'souvenir', 'ticket'];

/* ── facts derived for cards ── */

const hash = (s: string) => {
  let h = 2166136261;
  for (let i = 0; i < s.length; i++) h = Math.imul(h ^ s.charCodeAt(i), 16777619);
  return h >>> 0;
};

/** Places that carry a "like" count: somewhere you would recommend. */
export const likeable = (p: Poi) => p.category === 'food' || p.category === 'shop';
/** A stable, plausible like count for the synthetic station. */
export const baseLikes = (p: Poi) => (likeable(p) ? 3 + (hash(p.id) % 58) : 0);

/** Opens at or before 07:00 — the "early opening" filter. */
export function opensEarly(p: Poi): boolean {
  if (!p.hours) return false;
  if (p.hours.allDay) return true;
  const [h, m] = p.hours.open.split(':').map(Number);
  return h * 60 + m <= 7 * 60;
}

/** Table bookings: sit-down places only, and never while every seat is taken. */
export const takesReservations = (p: Poi) => p.category === 'food' && (p.seats ?? 0) >= 20;
export const canReserveNow = (p: Poi) => takesReservations(p) && p.crowd !== 2;

/** A locker bank with a bay big enough for a suitcase. */
export const hasLargeBay = (p: Poi) => !!p.locker?.rows.some((r) => r.size === 'L' || r.size === 'LW');

export const CROWD_LABEL: Record<0 | 1 | 2, L10n> = {
  0: l('空いている', 'Not busy'),
  1: l('やや混雑', 'A little busy'),
  2: l('満室', 'Full'),
};
