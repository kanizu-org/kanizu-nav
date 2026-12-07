/**
 * Clean-room Coin Locker Availability telemetry provider — dev builds only.
 *
 * The package states bays by size (`Poi.lockerBays`), never availability, so every
 * count here is simulated. A release build hydrates nothing and fetches nothing, and
 * a dev build shows each simulated row under a "Demo data" badge.
 *
 * Supports:
 *   1. Optional dev-only sidecar JSON at `/__demo-stores/<stationId>.lockers.json`
 *      (silently falls back on 404 / non-dev / non-JSON / parse error with zero console errors).
 *   2. Deterministic demo availability synthesis (`synthesizeLockerInfo(poiId)`) for any loaded
 *      `.knznav` `category === 'locker'` POI that does not already carry `poi.locker`.
 *
 * All payment labels and dimensions are strictly operator-neutral.
 */
import type { L10n, Locale, LockerInfo, LockerRow, LockerSize, Station } from '../domain/types.ts';
import { isDevBuild } from './aboutContent.ts';

export type LockerBankStatus = 'available' | 'few' | 'full' | 'unknown';

export interface LockerSidecarEntry {
  poi_id: string;
  rows: LockerRow[];
  reservable?: boolean;
  payment?: L10n;
  payment_methods?: string[];
}

export interface LockerSidecarFile {
  schema_version: string;
  station_id: string;
  lockers: LockerSidecarEntry[];
}

export interface LockerTelemetryProvider {
  /** Fetch optional station-wide locker availability overrides keyed by `poi.id`. */
  fetchStationLockers(stationId: string): Promise<Map<string, LockerInfo>>;
  /** Deterministic availability synthesis for a `.knznav` locker POI without live telemetry. */
  synthesize(poiId: string): LockerInfo;
}

const DEMO_STORES_PREFIX = '/__demo-stores/';
const VALID_SIZES = new Set<LockerSize>(['SS', 'S', 'M', 'L', 'LW', 'XL']);

interface SizeSpec {
  size: 'S' | 'M' | 'L' | 'XL';
  priceYen: number;
  dimsCm: string;
}

const DEMO_SIZE_SPECS: readonly SizeSpec[] = [
  { size: 'S', priceYen: 300, dimsCm: '35×35×57' },
  { size: 'M', priceYen: 500, dimsCm: '55×35×57' },
  { size: 'L', priceYen: 700, dimsCm: '84×35×57' },
  { size: 'XL', priceYen: 900, dimsCm: '113×35×57' },
];

const PAYMENT_PROFILES: readonly { methods: string[]; label: L10n }[] = [
  {
    methods: ['Transit IC', 'Cashless', 'Cash'],
    label: { ja: '交通系IC・キャッシュレス・現金', en: 'Transit IC · Cashless · Cash' },
  },
  {
    methods: ['Transit IC', 'Cashless'],
    label: { ja: '交通系IC・キャッシュレス', en: 'Transit IC · Cashless' },
  },
  {
    methods: ['Transit IC', 'Cash'],
    label: { ja: '交通系IC・現金', en: 'Transit IC · Cash' },
  },
];

/** Stable FNV-1a 32-bit hash for deterministic synthesis from `poiId`. */
function hashPoiId(input: string): number {
  let h = 0x811c9dc5;
  for (let i = 0; i < input.length; i++) {
    h ^= input.charCodeAt(i);
    h = Math.imul(h, 0x01000193);
  }
  return h >>> 0;
}

function nextRand(state: number): number {
  // xorshift32
  let x = state || 0x9e3779b9;
  x ^= x << 13;
  x ^= x >>> 17;
  x ^= x << 5;
  return x >>> 0;
}

/**
 * Deterministically synthesize realistic S / M / L / XL availability for a `.knznav` coin locker POI.
 * Same `poiId` always yields the exact same counts, dimensions, rates, and payment badges.
 */
export function synthesizeLockerInfo(poiId: string): LockerInfo {
  let r = hashPoiId(`locker:${poiId}`);
  const step = () => {
    r = nextRand(r);
    return r;
  };

  const totals: Record<'S' | 'M' | 'L' | 'XL', number> = {
    S: 12 + (step() % 5) * 4, // 12..28
    M: 8 + (step() % 5) * 2, // 8..16
    L: 4 + (step() % 4) * 2, // 4..10
    XL: 2 + (step() % 3) * 2, // 2..6
  };

  // Distribution across banks: ~10% full, ~20% few left, ~70% available
  const bucket = step() % 10;
  let rows: LockerRow[];

  if (bucket === 0) {
    rows = DEMO_SIZE_SPECS.map((spec) => ({
      size: spec.size,
      priceYen: spec.priceYen,
      dimsCm: spec.dimsCm,
      total: totals[spec.size],
      free: 0,
    }));
  } else if (bucket <= 2) {
    const sFree = 1 + (step() % 2);
    const mFree = step() % 2;
    rows = DEMO_SIZE_SPECS.map((spec) => {
      const total = totals[spec.size];
      const free = spec.size === 'S' ? Math.min(total, sFree) : spec.size === 'M' ? Math.min(total, mFree) : 0;
      return { size: spec.size, priceYen: spec.priceYen, dimsCm: spec.dimsCm, total, free };
    });
  } else {
    rows = DEMO_SIZE_SPECS.map((spec) => {
      const total = totals[spec.size];
      let free: number;
      if (spec.size === 'S') {
        free = Math.max(2, Math.round(total * (0.35 + ((step() % 45) / 100))));
      } else if (spec.size === 'M') {
        free = Math.max(1, Math.round(total * (0.25 + ((step() % 45) / 100))));
      } else if (spec.size === 'L') {
        free = step() % 4 === 0 ? 0 : Math.max(1, Math.round(total * (0.2 + ((step() % 40) / 100))));
      } else {
        free = step() % 3 === 0 ? 0 : 1 + (step() % Math.max(1, Math.min(3, total)));
      }
      return {
        size: spec.size,
        priceYen: spec.priceYen,
        dimsCm: spec.dimsCm,
        total,
        free: Math.min(total, free),
      };
    });
  }

  const payProfile = PAYMENT_PROFILES[step() % PAYMENT_PROFILES.length];
  const reservable = step() % 3 !== 0;

  return {
    rows,
    reservable,
    payment: payProfile.label,
    paymentMethods: [...payProfile.methods],
  };
}

/** Overall locker bank status accounting for an optional held reservation. */
export function lockerBankStatus(locker: LockerInfo | undefined, held?: LockerSize): LockerBankStatus {
  if (!locker || locker.rows.length === 0) return 'unknown';
  let known = false;
  let freeSum = 0;
  let totalKnown = 0;
  for (const row of locker.rows) {
    if (row.free == null) continue;
    known = true;
    const heldDelta = held === row.size ? 1 : 0;
    freeSum += Math.max(0, row.free - heldDelta);
    totalKnown += row.total;
  }
  if (!known) return 'unknown';
  if (freeSum === 0) return 'full';
  if (totalKnown > 0 && freeSum / totalKnown <= 0.25) return 'few';
  return 'available';
}

/** Extract operator-neutral payment badge keys from a `LockerInfo`. */
export function extractLockerPaymentMethods(locker: LockerInfo, locale: Locale = 'ja'): string[] {
  if (locker.paymentMethods && locker.paymentMethods.length > 0) {
    return locker.paymentMethods;
  }
  const combined = `${locker.payment.ja} ${locker.payment.en}`.toLowerCase();
  const badges: string[] = [];
  if (combined.includes('交通系ic') || combined.includes('transit ic') || combined.includes('ic card')) {
    badges.push('Transit IC');
  }
  if (combined.includes('キャッシュレス') || combined.includes('cashless')) {
    badges.push('Cashless');
  }
  if (combined.includes('現金') || /\bcash\b/.test(combined)) {
    badges.push('Cash');
  }
  if (badges.length > 0) return badges;
  const fallback = locale === 'en' ? (locker.payment.en || locker.payment.ja) : (locker.payment.ja || locker.payment.en);
  return fallback ? [fallback] : [];
}

function sanitizeLockerRow(raw: unknown): LockerRow | null {
  if (!raw || typeof raw !== 'object') return null;
  const o = raw as Record<string, unknown>;
  if (typeof o.size !== 'string' || !VALID_SIZES.has(o.size as LockerSize)) return null;
  const priceYen = typeof o.priceYen === 'number' ? o.priceYen : typeof o.price_yen === 'number' ? o.price_yen : NaN;
  const total = typeof o.total === 'number' ? o.total : NaN;
  const rawFree = o.free;
  const dimsCm = typeof o.dimsCm === 'string' ? o.dimsCm.trim() : typeof o.dims_cm === 'string' ? o.dims_cm.trim() : '';
  if (!Number.isFinite(priceYen) || priceYen < 0) return null;
  if (!Number.isInteger(total) || total <= 0) return null;
  if (rawFree !== null && (typeof rawFree !== 'number' || !Number.isInteger(rawFree) || rawFree < 0 || rawFree > total)) {
    return null;
  }
  if (!dimsCm) return null;
  return {
    size: o.size as LockerSize,
    priceYen: Math.round(priceYen),
    free: rawFree,
    total,
    dimsCm,
  };
}

function sanitizeLockerEntry(raw: unknown): { poiId: string; info: LockerInfo } | null {
  if (!raw || typeof raw !== 'object') return null;
  const o = raw as Record<string, unknown>;
  const poiId = typeof o.poi_id === 'string' ? o.poi_id.trim() : '';
  if (!poiId || !Array.isArray(o.rows)) return null;
  const rows = o.rows.map(sanitizeLockerRow).filter((r): r is LockerRow => r !== null);
  if (rows.length === 0) return null;

  const paymentMethods = Array.isArray(o.payment_methods)
    ? o.payment_methods.filter((v): v is string => typeof v === 'string' && v.trim().length > 0).map((v) => v.trim())
    : undefined;

  let payment: L10n;
  if (o.payment && typeof o.payment === 'object') {
    const p = o.payment as Record<string, unknown>;
    const ja = typeof p.ja === 'string' && p.ja.trim() ? p.ja.trim() : '';
    const en = typeof p.en === 'string' && p.en.trim() ? p.en.trim() : '';
    payment = { ja: ja || en || '交通系IC・キャッシュレス', en: en || ja || 'Transit IC · Cashless' };
  } else if (paymentMethods && paymentMethods.length > 0) {
    payment = { ja: paymentMethods.join('・'), en: paymentMethods.join(' · ') };
  } else {
    payment = { ja: '交通系IC・キャッシュレス', en: 'Transit IC · Cashless' };
  }

  return {
    poiId,
    info: {
      rows,
      reservable: o.reservable === true,
      payment,
      paymentMethods,
    },
  };
}

/**
 * Fetch optional dev-only locker telemetry sidecar JSON from `/__demo-stores/<stationId>.lockers.json`.
 * Silently falls back to an empty map on 404, non-JSON, network, or parse error (zero console errors).
 */
export async function fetchLockerSidecar(stationId: string): Promise<Map<string, LockerInfo>> {
  const result = new Map<string, LockerInfo>();
  if (!stationId || typeof fetch !== 'function') return result;
  try {
    const res = await fetch(`${DEMO_STORES_PREFIX}${encodeURIComponent(stationId)}.lockers.json`, {
      cache: 'no-store',
      headers: { Accept: 'application/json' },
    });
    if (!res.ok || res.status === 204) return result;
    const ct = res.headers.get('content-type') ?? '';
    if (ct && !ct.toLowerCase().includes('json')) return result;
    const data = (await res.json()) as Partial<LockerSidecarFile> | null;
    if (!data || !Array.isArray(data.lockers)) return result;
    for (const entry of data.lockers) {
      const sanitized = sanitizeLockerEntry(entry);
      if (sanitized) result.set(sanitized.poiId, sanitized.info);
    }
    return result;
  } catch {
    return result;
  }
}

export const defaultLockerTelemetryProvider: LockerTelemetryProvider = {
  fetchStationLockers: fetchLockerSidecar,
  synthesize: synthesizeLockerInfo,
};

/**
 * Return a station with `.knznav` `locker` POIs hydrated from sidecar overrides and/or
 * the deterministic provider. Never mutates the input station or the synthetic station's
 * hand-authored lockers. A release build (`isDev` false) returns the station untouched.
 */
export function hydrateStationLockers(
  station: Station,
  overrides?: ReadonlyMap<string, LockerInfo>,
  provider: LockerTelemetryProvider = defaultLockerTelemetryProvider,
  isDev: boolean = isDevBuild(),
): Station {
  if (!isDev) return station;
  let changed = false;
  const nextPois = station.pois.map((poi) => {
    if (poi.category !== 'locker' || poi.counter) return poi;
    const override = overrides?.get(poi.id);
    if (override) {
      changed = true;
      return { ...poi, locker: override };
    }
    if (poi.locker) return poi;
    changed = true;
    return { ...poi, locker: provider.synthesize(poi.id) };
  });

  return changed ? { ...station, pois: nextPois } : station;
}
