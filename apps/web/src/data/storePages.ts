/**
 * Clean-room Store Pages data model, synthetic demo fixtures (桜町中央駅 only),
 * and optional dev-only sidecar loader (`/__demo-stores/<stationId>.json`).
 *
 * All built-in entries belong strictly to the synthetic station `sakuramachi-central`.
 */
import type { Locale, Poi } from '../domain/types.ts';
import { seededUuid } from './uuid.ts';

export interface StoreProfile {
  poi_id: string;
  match_names?: string[];
  display_name_ja: string;
  display_name_en: string;
  category_badge: string;
  category_badge_ja?: string;
  /** Resolved URL or data URI; relative paths are resolved under `/__demo-stores/`. */
  hero_image?: string;
  floor_label?: string;
  building_label?: string;
  building_label_ja?: string;
  hours?: string;
  description_ja: string;
  description_en: string;
  tags?: string[];
}

export interface StoreSidecarFile {
  schema_version: string;
  station_id: string;
  stores: StoreProfile[];
}

const DEMO_STORES_PREFIX = '/__demo-stores/';
const SAFE_DATA_IMAGE_RE = /^data:image\/(?:svg\+xml|png|jpeg|jpg|webp|avif|gif)(?:;charset=[^;,]+)?(?:;base64)?,/i;

/**
 * Resolve a `hero_image` value to a safe browser URL or data URI.
 * Relative paths (e.g. `"images/cafe.jpg"`) resolve under `/__demo-stores/`.
 * Unsafe schemes (`javascript:`, `data:text/html`, etc.) and path traversal (`..`) return `undefined`.
 */
export function resolveHeroImageUrl(heroImage?: string | null): string | undefined {
  if (typeof heroImage !== 'string') return undefined;
  const trimmed = heroImage.trim();
  if (!trimmed || trimmed.includes('\0') || trimmed.includes('\\')) return undefined;

  if (SAFE_DATA_IMAGE_RE.test(trimmed)) return trimmed;

  if (/^https:\/\//i.test(trimmed)) {
    try {
      const parsed = new URL(trimmed);
      if (parsed.protocol === 'https:') return parsed.href;
    } catch {
      return undefined;
    }
    return undefined;
  }

  // Reject any other explicit URI scheme (http:, javascript:, vbscript:, file:, data:text/html, …)
  if (/^[a-z][a-z0-9+.-]*:/i.test(trimmed)) return undefined;

  let rel: string;
  if (trimmed.startsWith(DEMO_STORES_PREFIX)) {
    rel = trimmed.slice(DEMO_STORES_PREFIX.length);
  } else if (trimmed.startsWith('/')) {
    return undefined;
  } else {
    rel = trimmed.replace(/^(?:\.\/)+/, '');
  }

  if (!rel) return undefined;
  const rawSegments = rel.split('/');
  const encodedSegments: string[] = [];
  for (const seg of rawSegments) {
    if (!seg) return undefined;
    let decoded: string;
    try {
      decoded = decodeURIComponent(seg);
    } catch {
      return undefined;
    }
    if (
      !decoded ||
      decoded === '.' ||
      decoded === '..' ||
      decoded.includes('/') ||
      decoded.includes('\\') ||
      decoded.includes('\0')
    ) {
      return undefined;
    }
    encodedSegments.push(encodeURIComponent(decoded));
  }
  return `${DEMO_STORES_PREFIX}${encodedSegments.join('/')}`;
}

function svgUri(svg: string): string {
  return `data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg.trim())}`;
}

/* ─────────────── Editorial architectural SVG illustrations (16:9) ─────────────── */

const HERO_TODAISHA_COFFEE = svgUri(`
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 800 450" fill="none">
  <defs>
    <linearGradient id="bg" x1="0" y1="0" x2="800" y2="450" gradientUnits="userSpaceOnUse">
      <stop offset="0%" stop-color="#f3ece1"/>
      <stop offset="55%" stop-color="#e5d7c3"/>
      <stop offset="100%" stop-color="#cfb89b"/>
    </linearGradient>
    <linearGradient id="sun" x1="120" y1="0" x2="620" y2="380" gradientUnits="userSpaceOnUse">
      <stop offset="0%" stop-color="#fff8eb" stop-opacity="0.72"/>
      <stop offset="100%" stop-color="#fff8eb" stop-opacity="0"/>
    </linearGradient>
    <linearGradient id="wood" x1="0" y1="290" x2="0" y2="450" gradientUnits="userSpaceOnUse">
      <stop offset="0%" stop-color="#9e6d47"/>
      <stop offset="100%" stop-color="#6e462a"/>
    </linearGradient>
  </defs>
  <rect width="800" height="450" fill="url(#bg)"/>
  <polygon points="180,0 520,0 740,450 280,450" fill="url(#sun)"/>
  <!-- Architectural station concourse arches -->
  <path d="M56 300V128a104 104 0 0 1 208 0v172" stroke="#b9a38b" stroke-width="2" fill="#efe6d8" fill-opacity="0.55"/>
  <path d="M296 300V128a104 104 0 0 1 208 0v172" stroke="#b9a38b" stroke-width="2" fill="#f5eee3" fill-opacity="0.62"/>
  <path d="M536 300V128a104 104 0 0 1 208 0v172" stroke="#b9a38b" stroke-width="2" fill="#efe6d8" fill-opacity="0.45"/>
  <!-- Hanging brass pendant lamps -->
  <line x1="160" y1="0" x2="160" y2="112" stroke="#473729" stroke-width="2.5"/>
  <path d="M126 142c0-18 15-30 34-30s34 12 34 30h-68Z" fill="#0f6d72"/>
  <ellipse cx="160" cy="144" rx="22" ry="5" fill="#fff1cc"/>
  <line x1="400" y1="0" x2="400" y2="96" stroke="#473729" stroke-width="2.5"/>
  <path d="M362 130c0-20 17-34 38-34s38 14 38 34h-76Z" fill="#0f6d72"/>
  <ellipse cx="400" cy="132" rx="25" ry="5.5" fill="#fff1cc"/>
  <line x1="640" y1="0" x2="640" y2="112" stroke="#473729" stroke-width="2.5"/>
  <path d="M606 142c0-18 15-30 34-30s34 12 34 30h-68Z" fill="#0f6d72"/>
  <ellipse cx="640" cy="144" rx="22" ry="5" fill="#fff1cc"/>
  <!-- Coffee bar counter -->
  <rect x="0" y="294" width="800" height="22" fill="#e7dac7"/>
  <rect x="0" y="316" width="800" height="134" fill="url(#wood)"/>
  <g stroke="#5b371e" stroke-opacity="0.35" stroke-width="2">
    <line x1="60" y1="316" x2="60" y2="450"/><line x1="120" y1="316" x2="120" y2="450"/>
    <line x1="180" y1="316" x2="180" y2="450"/><line x1="240" y1="316" x2="240" y2="450"/>
    <line x1="300" y1="316" x2="300" y2="450"/><line x1="360" y1="316" x2="360" y2="450"/>
    <line x1="420" y1="316" x2="420" y2="450"/><line x1="480" y1="316" x2="480" y2="450"/>
    <line x1="540" y1="316" x2="540" y2="450"/><line x1="600" y1="316" x2="600" y2="450"/>
    <line x1="660" y1="316" x2="660" y2="450"/><line x1="720" y1="316" x2="720" y2="450"/>
  </g>
  <!-- Pour-over coffee stand & ceramic cups -->
  <rect x="278" y="220" width="92" height="74" rx="6" fill="#2b2520"/>
  <rect x="290" y="232" width="68" height="26" rx="4" fill="#463d35"/>
  <circle cx="308" cy="245" r="5" fill="#d9a15b"/><circle cx="340" cy="245" r="5" fill="#0f6d72"/>
  <!-- Glass server & pour-over dripper -->
  <path d="M432 232h48l-13 24h-22l-13-24Z" fill="#f7f4ee" stroke="#2d2620" stroke-width="2.5"/>
  <path d="M437 256h38l8 38h-54l8-38Z" fill="#5e361c" fill-opacity="0.88" stroke="#2d2620" stroke-width="2.5"/>
  <!-- Rising steam ribbons -->
  <path d="M450 220c-8-12 8-22 0-34M464 218c-8-12 8-22 0-34" stroke="#fffaf2" stroke-width="3" stroke-linecap="round" opacity="0.8"/>
  <!-- Porcelain cup on saucer -->
  <path d="M518 264h44v18c0 9-8 12-22 12s-22-3-22-12v-18Z" fill="#faf7f2" stroke="#2d2620" stroke-width="2.5"/>
  <path d="M562 269h8a6 6 0 0 1 0 12h-8" stroke="#2d2620" stroke-width="2.5"/>
  <!-- Lighthouse lantern emblem on back wall -->
  <circle cx="400" cy="186" r="24" fill="#0f6d72" fill-opacity="0.14"/>
  <path d="M393 200l3-24h8l3 24h-14Z" fill="#0f6d72"/>
  <rect x="394" y="168" width="12" height="7" rx="2" fill="#e6a840"/>
  <path d="M391 168l9-7 9 7h-18Z" fill="#0f6d72"/>
</svg>
`);

const HERO_ORIZUME_EKIBEN = svgUri(`
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 800 450" fill="none">
  <defs>
    <linearGradient id="bg2" x1="0" y1="0" x2="800" y2="450" gradientUnits="userSpaceOnUse">
      <stop offset="0%" stop-color="#f6efe5"/>
      <stop offset="60%" stop-color="#eadbc6"/>
      <stop offset="100%" stop-color="#d7bfa0"/>
    </linearGradient>
    <linearGradient id="cedar" x1="0" y1="0" x2="0" y2="260" gradientUnits="userSpaceOnUse">
      <stop offset="0%" stop-color="#c99b66"/>
      <stop offset="100%" stop-color="#a87642"/>
    </linearGradient>
  </defs>
  <rect width="800" height="450" fill="url(#bg2)"/>
  <!-- Cedar lattice wall (koshi) -->
  <g fill="url(#cedar)" fill-opacity="0.34">
    <rect x="40" y="0" width="14" height="310"/><rect x="84" y="0" width="14" height="310"/>
    <rect x="128" y="0" width="14" height="310"/><rect x="172" y="0" width="14" height="310"/>
    <rect x="614" y="0" width="14" height="310"/><rect x="658" y="0" width="14" height="310"/>
    <rect x="702" y="0" width="14" height="310"/><rect x="746" y="0" width="14" height="310"/>
  </g>
  <!-- Indigo noren curtain panels -->
  <g>
    <rect x="232" y="0" width="98" height="150" rx="4" fill="#243a56"/>
    <rect x="350" y="0" width="100" height="150" rx="4" fill="#243a56"/>
    <rect x="470" y="0" width="98" height="150" rx="4" fill="#243a56"/>
    <!-- Folded paper diamond crest (orizume motif) -->
    <polygon points="400,48 424,72 400,96 376,72" stroke="#f6efe5" stroke-width="3.5" fill="none"/>
    <polygon points="400,59 413,72 400,85 387,72" fill="#e06742"/>
  </g>
  <!-- Display counter & stacked bento boxes -->
  <rect x="0" y="302" width="800" height="148" fill="#593c26"/>
  <rect x="0" y="286" width="800" height="20" fill="#efe2cd"/>
  <!-- Bento box 1: vermilion cord -->
  <rect x="190" y="216" width="124" height="70" rx="7" fill="#d9b482" stroke="#5b3d24" stroke-width="3"/>
  <rect x="242" y="216" width="20" height="70" fill="#c83f2b"/>
  <circle cx="252" cy="251" r="10" fill="#f7f1e5"/>
  <!-- Bento box 2: double-tier lacquered -->
  <rect x="342" y="196" width="136" height="46" rx="7" fill="#2b2623" stroke="#181512" stroke-width="2.5"/>
  <rect x="342" y="242" width="136" height="44" rx="7" fill="#a83526" stroke="#181512" stroke-width="2.5"/>
  <rect x="398" y="196" width="24" height="90" fill="#e8c374"/>
  <!-- Bento box 3: matcha wrap -->
  <rect x="506" y="220" width="118" height="66" rx="7" fill="#eef2e4" stroke="#3c5a3f" stroke-width="3"/>
  <path d="M506 253h118" stroke="#3c5a3f" stroke-width="6"/>
  <circle cx="565" cy="253" r="11" fill="#3c5a3f"/>
</svg>
`);

const HERO_YUKIYANAGI_TEA = svgUri(`
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 800 450" fill="none">
  <defs>
    <linearGradient id="sky" x1="0" y1="0" x2="800" y2="450" gradientUnits="userSpaceOnUse">
      <stop offset="0%" stop-color="#e5eff0"/>
      <stop offset="55%" stop-color="#eff4ee"/>
      <stop offset="100%" stop-color="#dbe6df"/>
    </linearGradient>
    <linearGradient id="beam" x1="650" y1="0" x2="180" y2="450" gradientUnits="userSpaceOnUse">
      <stop offset="0%" stop-color="#ffffff" stop-opacity="0.72"/>
      <stop offset="100%" stop-color="#ffffff" stop-opacity="0"/>
    </linearGradient>
  </defs>
  <rect width="800" height="450" fill="url(#sky)"/>
  <polygon points="480,0 800,0 800,260 220,450 80,450" fill="url(#beam)"/>
  <!-- Mezzanine panoramic window mullions -->
  <g stroke="#7d9896" stroke-opacity="0.45" stroke-width="3">
    <line x1="160" y1="0" x2="160" y2="300"/>
    <line x1="320" y1="0" x2="320" y2="300"/>
    <line x1="480" y1="0" x2="480" y2="300"/>
    <line x1="640" y1="0" x2="640" y2="300"/>
    <line x1="0" y1="210" x2="800" y2="210"/>
  </g>
  <!-- Distant train canopy silhouette -->
  <path d="M0 245 Q400 198 800 245 L800 300 L0 300 Z" fill="#c3d4d2" fill-opacity="0.55"/>
  <!-- Mezzanine rail -->
  <rect x="0" y="286" width="800" height="12" fill="#5e7675"/>
  <!-- Tea lounge oak table -->
  <rect x="0" y="324" width="800" height="126" fill="#d9c6ac"/>
  <rect x="0" y="310" width="800" height="16" fill="#ede0cd"/>
  <!-- Kyusu teapot & twin teacups -->
  <ellipse cx="352" cy="296" rx="46" ry="30" fill="#2c4a48"/>
  <rect x="330" y="258" width="44" height="12" rx="6" fill="#1e3534"/>
  <circle cx="352" cy="254" r="6" fill="#1e3534"/>
  <path d="M306 292l-26-12" stroke="#2c4a48" stroke-width="11" stroke-linecap="round"/>
  <path d="M396 294l34-10" stroke="#2c4a48" stroke-width="10" stroke-linecap="round"/>
  <!-- Two ceramic cups -->
  <rect x="462" y="276" width="38" height="34" rx="8" fill="#faf9f5" stroke="#2c4a48" stroke-width="2.5"/>
  <rect x="518" y="280" width="34" height="30" rx="8" fill="#eef4ea" stroke="#2c4a48" stroke-width="2.5"/>
  <!-- Botanical spirea (yukiyanagi) graceful branch -->
  <path d="M74 310 Q140 185 268 134" stroke="#486b57" stroke-width="3.5" stroke-linecap="round"/>
  <g fill="#ffffff" stroke="#85a894" stroke-width="1.5">
    <circle cx="130" cy="232" r="7"/><circle cx="156" cy="202" r="8"/><circle cx="188" cy="176" r="7"/>
    <circle cx="222" cy="154" r="8"/><circle cx="256" cy="138" r="7"/><circle cx="174" cy="212" r="6"/>
  </g>
</svg>
`);

const HERO_TSUKINO_WAGASHI = svgUri(`
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 800 450" fill="none">
  <defs>
    <linearGradient id="bg4" x1="0" y1="0" x2="800" y2="450" gradientUnits="userSpaceOnUse">
      <stop offset="0%" stop-color="#1e2a3a"/>
      <stop offset="60%" stop-color="#29394f"/>
      <stop offset="100%" stop-color="#374b66"/>
    </linearGradient>
    <radialGradient id="moonGlow" cx="62%" cy="32%" r="36%">
      <stop offset="0%" stop-color="#fff4cc" stop-opacity="0.45"/>
      <stop offset="100%" stop-color="#fff4cc" stop-opacity="0"/>
    </radialGradient>
  </defs>
  <rect width="800" height="450" fill="url(#bg4)"/>
  <rect width="800" height="450" fill="url(#moonGlow)"/>
  <!-- Shoji screen geometry -->
  <g stroke="#ffffff" stroke-opacity="0.12" stroke-width="2">
    <line x1="200" y1="0" x2="200" y2="300"/><line x1="400" y1="0" x2="400" y2="300"/>
    <line x1="600" y1="0" x2="600" y2="300"/><line x1="0" y1="100" x2="800" y2="100"/>
    <line x1="0" y1="200" x2="800" y2="200"/>
  </g>
  <!-- Golden crescent moon -->
  <path d="M518 82a64 64 0 1 0 58 92 50 50 0 1 1-58-92Z" fill="#f3d78a"/>
  <!-- Minimalist plaster gallery plinth -->
  <rect x="0" y="302" width="800" height="148" fill="#f3efe6"/>
  <rect x="0" y="294" width="800" height="10" fill="#dfd7c7"/>
  <!-- Lacquered wagashi tray -->
  <rect x="218" y="270" width="364" height="24" rx="5" fill="#1b1c20"/>
  <!-- Three seasonal wagashi confections -->
  <circle cx="304" cy="248" r="24" fill="#f2d9dc" stroke="#d8aeb5" stroke-width="2"/>
  <circle cx="304" cy="248" r="7" fill="#e598a6"/>
  <circle cx="400" cy="246" r="26" fill="#c7d8b6" stroke="#8ea67a" stroke-width="2"/>
  <path d="M388 246 Q400 232 412 246 Q400 260 388 246Z" fill="#7a9464"/>
  <circle cx="496" cy="248" r="24" fill="#f5e6be" stroke="#d9bf78" stroke-width="2"/>
  <circle cx="496" cy="248" r="8" fill="#d9a441"/>
</svg>
`);

/**
 * Clean-room synthetic Store Profiles for `sakuramachi-central` (`apps/web/src/data/sakuramachi.ts`).
 * Enables Store Pages to be demonstrated and tested without any `local-data/` sidecar.
 */
export const SYNTHETIC_STORE_PROFILES: StoreProfile[] = [
  {
    poi_id: seededUuid('poi/cafe-todaisha'),
    match_names: ['珈琲 灯台舎', 'Todaisha Coffee', '灯台舎'],
    display_name_ja: '珈琲 灯台舎',
    display_name_en: 'Todaisha Coffee',
    category_badge: 'Cafe & Roastery',
    category_badge_ja: '自家焙煎カフェ',
    hero_image: HERO_TODAISHA_COFFEE,
    floor_label: '1F',
    building_label: 'North Concourse',
    building_label_ja: '北口コンコース',
    hours: '06:30–21:30',
    description_ja:
      '北口コンコースの自然光が差し込む自家焙煎コーヒースタンド。1杯ずつ丁寧に抽出するハンドドリップと季節の焼き菓子を用意しています。電源つきのカウンター席と、ベビーカーや車いすのまま利用できる段差のないテーブル席を備えています。',
    description_en:
      'A sunlit house-roast coffee bar on the north concourse serving hand-poured single-origin brews and seasonal bakes. Features powered counter seats and wide, step-free tables built for strollers and wheelchairs.',
    tags: ['Step-free', 'Wi-Fi', 'Transit IC', 'Takeout', 'Power outlets'],
  },
  {
    poi_id: seededUuid('poi/bento-orizume'),
    match_names: ['駅弁 桜町折詰堂', 'Orizumedo Ekiben', '桜町折詰堂'],
    display_name_ja: '駅弁 桜町折詰堂',
    display_name_en: 'Orizumedo Ekiben',
    category_badge: 'Ekiben & Deli',
    category_badge_ja: '駅弁・折詰',
    hero_image: HERO_ORIZUME_EKIBEN,
    floor_label: '1F',
    building_label: 'North Concourse East',
    building_label_ja: '北口コンコース東',
    hours: '06:00–21:00',
    description_ja:
      '旬の地元食材を詰めた折詰弁当が毎朝30種ならぶ駅弁専門店。特急列車での移動や手土産に喜ばれる季節限定の二段重や、温かい出汁と楽しめる特製むすびも人気です。',
    description_en:
      'A specialty ekiben shop stocking thirty seasonal boxed lunches each morning using regional ingredients. Known for limited two-tier cedar boxes tailored for express train journeys.',
    tags: ['Takeout', 'Transit IC', 'Step-free', 'Tax-free'],
  },
  {
    poi_id: seededUuid('poi/cafe-harunire'),
    match_names: [
      'ユキヤナギ喫茶室 桜町中央ステーションラウンジ店',
      'Yukiyanagi Tea Room — Sakuramachi Central Station Lounge',
      'ユキヤナギ喫茶室',
    ],
    display_name_ja: 'ユキヤナギ喫茶室',
    display_name_en: 'Yukiyanagi Tea Room',
    category_badge: 'Tea Lounge',
    category_badge_ja: '喫茶・ラウンジ',
    hero_image: HERO_YUKIYANAGI_TEA,
    floor_label: 'M2F',
    building_label: 'Transfer Mezzanine',
    building_label_ja: '中2階 のりかえ通路',
    hours: '07:00–21:00',
    description_ja:
      '特急線のりかえ改札の手前、ホームを見下ろす中2階のティールーム。急須で淹れる煎茶と和紅茶、軽食を落ち着いた空間で楽しめます。エレベーター直結で乗り換え前のひと休みに最適です。',
    description_en:
      'An airy mezzanine tea room overlooking the platforms just before the Express transfer gate. Serves loose-leaf sencha, Japanese black tea, and light plates with direct elevator access.',
    tags: ['Step-free', 'Wi-Fi', 'Family', 'Reservations'],
  },
  {
    poi_id: seededUuid('poi/wagashi-tsukino'),
    match_names: ['和菓子 月乃兎', 'Tsukino-Usagi Wagashi', '月乃兎'],
    display_name_ja: '和菓子 月乃兎',
    display_name_en: 'Tsukino-Usagi Wagashi',
    category_badge: 'Sweets & Gifts',
    category_badge_ja: '和菓子・おみやげ',
    hero_image: HERO_TSUKINO_WAGASHI,
    floor_label: 'B1F',
    building_label: 'Underground Concourse',
    building_label_ja: '地下1階 コンコース',
    hours: '09:30–20:30',
    description_ja:
      '職人が毎朝仕上げる季節の上生菓子と、日持ちする最中・羊羹の詰め合わせを揃える和菓子処。手提げ袋やのし掛けにも対応し、出張や帰省の手土産選びに立ち寄りやすい一軒です。',
    description_en:
      'An artisanal wagashi shop offering fresh seasonal confections crafted each morning alongside gift-boxed monaka and yokan. Gift wrapping is available for travel and business visits.',
    tags: ['Tax-free', 'Transit IC', 'Takeout', 'Step-free'],
  },
];

/** NFKC-normalized, trimmed, collapsed-whitespace, case-insensitive key for fuzzy name matching. */
export function normalizeStoreName(value: string): string {
  return value.normalize('NFKC').trim().replace(/\s+/g, ' ').toLowerCase();
}

/**
 * Match a POI against loaded Store Profiles:
 *  1. Exact `poi.id === store.poi_id` match first.
 *  2. NFKC-normalized case-insensitive fallback comparing `poi.name.ja` / `poi.name.en`
 *     against `match_names`, `display_name_ja`, and `display_name_en`.
 */
export function matchStoreProfile(poi: Poi, stores: readonly StoreProfile[]): StoreProfile | undefined {
  if (!stores.length) return undefined;

  for (const s of stores) {
    if (s.poi_id && s.poi_id === poi.id) return s;
  }

  const poiNames = new Set<string>();
  for (const raw of [poi.name.ja, poi.name.en]) {
    if (raw) {
      const norm = normalizeStoreName(raw);
      if (norm) poiNames.add(norm);
    }
  }
  if (poiNames.size === 0) return undefined;

  for (const s of stores) {
    const candidates = [s.display_name_ja, s.display_name_en, ...(s.match_names ?? [])];
    for (const c of candidates) {
      if (!c) continue;
      const norm = normalizeStoreName(c);
      if (norm && poiNames.has(norm)) return s;
    }
  }

  return undefined;
}

function sanitizeStoreProfile(raw: unknown): StoreProfile | null {
  if (!raw || typeof raw !== 'object') return null;
  const o = raw as Record<string, unknown>;
  const poi_id = typeof o.poi_id === 'string' ? o.poi_id.trim() : '';
  const display_name_ja = typeof o.display_name_ja === 'string' ? o.display_name_ja.trim() : '';
  const display_name_en = typeof o.display_name_en === 'string' ? o.display_name_en.trim() : '';
  const category_badge = typeof o.category_badge === 'string' ? o.category_badge.trim() : '';
  const description_ja = typeof o.description_ja === 'string' ? o.description_ja.trim() : '';
  const description_en = typeof o.description_en === 'string' ? o.description_en.trim() : '';

  if (!poi_id && !display_name_ja && !display_name_en) return null;

  return {
    poi_id,
    match_names: Array.isArray(o.match_names)
      ? o.match_names.filter((v): v is string => typeof v === 'string' && v.trim().length > 0)
      : undefined,
    display_name_ja: display_name_ja || display_name_en,
    display_name_en: display_name_en || display_name_ja,
    category_badge: category_badge || 'Shop',
    category_badge_ja: typeof o.category_badge_ja === 'string' && o.category_badge_ja.trim() ? o.category_badge_ja.trim() : undefined,
    hero_image: resolveHeroImageUrl(typeof o.hero_image === 'string' ? o.hero_image : undefined),
    floor_label: typeof o.floor_label === 'string' && o.floor_label.trim() ? o.floor_label.trim() : undefined,
    building_label: typeof o.building_label === 'string' && o.building_label.trim() ? o.building_label.trim() : undefined,
    building_label_ja: typeof o.building_label_ja === 'string' && o.building_label_ja.trim() ? o.building_label_ja.trim() : undefined,
    hours: typeof o.hours === 'string' && o.hours.trim() ? o.hours.trim() : undefined,
    description_ja: description_ja || description_en,
    description_en: description_en || description_ja,
    tags: Array.isArray(o.tags)
      ? o.tags.filter((v): v is string => typeof v === 'string' && v.trim().length > 0)
      : undefined,
  };
}

/**
 * Fetch optional dev-only store sidecar JSON from `/__demo-stores/<stationId>.json`.
 * Silently falls back to `[]` on 404, non-JSON, network, or parse error (zero console errors).
 */
export async function fetchStoreSidecar(stationId: string): Promise<StoreProfile[]> {
  if (!stationId || typeof fetch !== 'function') return [];
  try {
    const res = await fetch(`${DEMO_STORES_PREFIX}${encodeURIComponent(stationId)}.json`, {
      cache: 'no-store',
      headers: { Accept: 'application/json' },
    });
    if (!res.ok || res.status === 204) return [];
    const ct = res.headers.get('content-type') ?? '';
    if (ct && !ct.toLowerCase().includes('json')) return [];
    const data = (await res.json()) as Partial<StoreSidecarFile> | null;
    if (!data || !Array.isArray(data.stores)) return [];
    return data.stores.map(sanitizeStoreProfile).filter((s): s is StoreProfile => s !== null);
  } catch {
    return [];
  }
}

/* ─────────────────────── Bilingual amenity tag formatting ────────────────────── */

const TAG_MAP: Record<string, { ja: string; en: string }> = {
  'step-free': { ja: '段差なし', en: 'Step-free' },
  'barrier-free': { ja: '段差なし', en: 'Step-free' },
  '段差なし': { ja: '段差なし', en: 'Step-free' },
  'wi-fi': { ja: 'Wi-Fi', en: 'Wi-Fi' },
  wifi: { ja: 'Wi-Fi', en: 'Wi-Fi' },
  'tax-free': { ja: '免税', en: 'Tax-free' },
  '免税': { ja: '免税', en: 'Tax-free' },
  'transit ic': { ja: '交通系IC', en: 'Transit IC' },
  'ic card': { ja: '交通系IC', en: 'Transit IC' },
  '交通系ic': { ja: '交通系IC', en: 'Transit IC' },
  cash: { ja: '現金', en: 'Cash' },
  '現金': { ja: '現金', en: 'Cash' },
  takeout: { ja: 'テイクアウト', en: 'Takeout' },
  'テイクアウト': { ja: 'テイクアウト', en: 'Takeout' },
  reservations: { ja: '予約可', en: 'Reservations' },
  '予約可': { ja: '予約可', en: 'Reservations' },
  family: { ja: 'ファミリー', en: 'Family' },
  'ファミリー': { ja: 'ファミリー', en: 'Family' },
  outdoor: { ja: '屋外', en: 'Outdoor' },
  '屋外': { ja: '屋外', en: 'Outdoor' },
  'power outlets': { ja: '電源あり', en: 'Power outlets' },
  '電源あり': { ja: '電源あり', en: 'Power outlets' },
  cashless: { ja: 'キャッシュレス', en: 'Cashless' },
  'キャッシュレス': { ja: 'キャッシュレス', en: 'Cashless' },
  'stroller friendly': { ja: 'ベビーカー可', en: 'Stroller friendly' },
  'ベビーカー可': { ja: 'ベビーカー可', en: 'Stroller friendly' },
};

export function formatStoreTag(tag: string, locale: Locale): string {
  const key = normalizeStoreName(tag);
  return TAG_MAP[key]?.[locale] ?? tag;
}

export function isStepFreeTag(tag: string): boolean {
  const key = normalizeStoreName(tag);
  return key === 'step-free' || key === 'barrier-free' || key === '段差なし';
}
