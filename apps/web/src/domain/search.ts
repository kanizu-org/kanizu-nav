import type { Locale, Poi } from './types.ts';

/**
 * Bilingual POI search. Folds width, case and kana so that 「といれ」「トイレ」
 * 「ﾄｲﾚ」 and "TOILET" all find the same record, in either UI language.
 */
export function normalize(s: string): string {
  return s
    .normalize('NFKC')
    .toLowerCase()
    .replace(/[ァ-ヶ]/g, (c) => String.fromCharCode(c.charCodeAt(0) - 0x60)) // katakana → hiragana
    .replace(/[\s　・･\-‐―ー—_.,、。()（）]/g, '');
}

export interface SearchHit {
  poi: Poi;
  score: number;
  /** [start, end) of the match inside the displayed name, when it is a literal substring. */
  range: [number, number] | null;
}

interface Indexed {
  poi: Poi;
  fields: { text: string; weight: number }[];
}

const indexCache = new WeakMap<Poi[], Indexed[]>();

function indexOf(pois: Poi[]): Indexed[] {
  let idx = indexCache.get(pois);
  if (!idx) {
    idx = pois.map((poi) => ({
      poi,
      fields: [
        { text: normalize(poi.name.ja), weight: 1 },
        { text: normalize(poi.name.en), weight: 1 },
        { text: normalize(poi.kind.ja), weight: 0.7 },
        { text: normalize(poi.kind.en), weight: 0.7 },
        ...(poi.search ?? []).map((s) => ({ text: normalize(s), weight: 0.85 })),
        ...(poi.tags ?? []).flatMap((t) => [
          { text: normalize(t.ja), weight: 0.5 },
          { text: normalize(t.en), weight: 0.5 },
        ]),
      ],
    }));
    indexCache.set(pois, idx);
  }
  return idx;
}

/**
 * Characters of `q` appear in order within a tight window of `text` — forgives a dropped
 * or extra letter ("restrom", "eskalator") without matching half the station.
 */
function subsequence(q: string, text: string): boolean {
  const slack = 2;
  for (let start = text.indexOf(q[0]); start >= 0; start = text.indexOf(q[0], start + 1)) {
    let i = 0;
    const end = Math.min(text.length, start + q.length + slack);
    for (let j = start; j < end && i < q.length; j++) if (text[j] === q[i]) i++;
    if (i === q.length) return true;
  }
  return false;
}

function literalRange(name: string, query: string): [number, number] | null {
  const q = query.trim();
  if (!q) return null;
  const at = name.toLowerCase().indexOf(q.toLowerCase());
  return at >= 0 ? [at, at + q.length] : null;
}

export function searchPois(pois: Poi[], query: string, locale: Locale, distanceOf?: (p: Poi) => number): SearchHit[] {
  const q = normalize(query);
  if (!q) return [];
  const hits: SearchHit[] = [];
  for (const { poi, fields } of indexOf(pois)) {
    let best = 0;
    for (const f of fields) {
      if (!f.text) continue;
      let s = 0;
      if (f.text === q) s = 100;
      else if (f.text.startsWith(q)) s = 80;
      else if (f.text.includes(q)) s = 60;
      else if (q.length >= 4 && subsequence(q, f.text)) s = 25;
      best = Math.max(best, s * f.weight);
    }
    if (best > 0) hits.push({ poi, score: best + poi.priority * 0.4, range: literalRange(poi.name[locale], query) });
  }
  hits.sort((a, b) => {
    const tier = Math.round(b.score / 12) - Math.round(a.score / 12);
    if (tier !== 0) return tier;
    // within the same relevance tier, closer wins (guarding Infinity - Infinity = NaN)
    const da = distanceOf?.(a.poi) ?? 0;
    const db = distanceOf?.(b.poi) ?? 0;
    if (da === db) return b.score - a.score;
    if (!Number.isFinite(da)) return !Number.isFinite(db) ? b.score - a.score : 1;
    if (!Number.isFinite(db)) return -1;
    return da - db;
  });
  return hits;
}
