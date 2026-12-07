/**
 * Place content (sidecar `.zip`) checks. Run: `npm run test:place-content`
 *
 *  1. strict `poi_id` join: a POI that only shares a name gets no store page
 *  2. core records → `StoreProfile`, and every rich section strictly conditional on data
 *  3. badge chips and the badge result filter; malformed phone / URL never render or throw; load copy and size cap
 *  4. the 6 MiB hero-photo LRU: 800×450 fit, eviction order, revocation, clear mid-decode
 */
import assert from 'node:assert/strict';
import {
  fitWithin,
  HERO_CACHE_BUDGET_BYTES,
  HERO_MAX_HEIGHT,
  HERO_MAX_WIDTH,
  HeroPhotoCache,
  type HeroPhoto,
} from '../src/data/heroPhotoCache.ts';
import {
  badgeIndex,
  BADGE_LABEL,
  CONTENT_BADGES,
  dialablePhone,
  isSidecarFile,
  loadedText,
  MAX_SIDECAR_BYTES,
  presentBadges,
  recordToStoreProfile,
  storeSections,
  type ContentRecord,
} from '../src/data/placeContent.ts';
import { matchStoreProfile, safeHttpsUrl, type StoreProfile } from '../src/data/storePages.ts';
import type { Poi } from '../src/domain/types.ts';

function poi(id: string, name = { ja: 'カフェ', en: 'Cafe' }): Poi {
  return { id, category: 'food', kind: { ja: '飲食', en: 'Food' }, name, levelId: 'L1', x: 0, y: 0, z: 0, nodeId: 1, zone: 'unpaid', priority: 1 };
}

let failures = 0;
const check = (name: string, fn: () => void | Promise<void>) =>
  Promise.resolve()
    .then(fn)
    .then(() => console.log(`  ✓ ${name}`))
    .catch((err) => {
      failures++;
      console.error(`  ✗ ${name}\n`, err);
    });

await check('1. strict poi_id join, no name fallback', () => {
  const record: ContentRecord = { poi_id: 'poi-a', summary: 'Coffee', badges: ['wifi'] };
  const profiles = [recordToStoreProfile(record)];
  assert.equal(matchStoreProfile(poi('poi-a'), profiles)?.poi_id, 'poi-a');
  // Same name, other id: nothing attaches.
  assert.equal(matchStoreProfile(poi('poi-b'), profiles), undefined);
  // A legacy profile carrying display names still only joins by id.
  const legacy: StoreProfile = { poi_id: 'poi-c', display_name_ja: 'カフェ', display_name_en: 'Cafe' };
  assert.equal(matchStoreProfile(poi('poi-a'), [legacy]), undefined);
});

await check('2. sections render strictly on data', () => {
  assert.deepEqual(storeSections(undefined), { hero: false, summary: false, description: false, hours: false, badges: false, contact: false });
  const hoursOnly = recordToStoreProfile({ poi_id: 'p', hours: '07:00-21:00', badges: [] });
  assert.deepEqual(storeSections(hoursOnly), { hero: false, summary: false, description: false, hours: true, badges: false, contact: false });
  const full = recordToStoreProfile({
    poi_id: 'p',
    summary: 's',
    description: 'd',
    hours: 'h',
    hero_image: 'images/p.jpg',
    phone: '000',
    url: 'https://example.invalid',
    badges: ['wifi', 'power'],
  });
  assert.deepEqual(storeSections(full), { hero: true, summary: true, description: true, hours: true, badges: true, contact: true });
  assert.equal(full.sidecar_hero, true);
  assert.equal(full.hero_image, undefined, 'sidecar photos never go through the URL resolver');
  for (const badge of CONTENT_BADGES) for (const label of Object.values(BADGE_LABEL[badge])) assert.ok(label.length > 0);
  assert.equal(isSidecarFile({ name: 'station.sidecar.zip' }), true);
  assert.equal(isSidecarFile({ name: 'station.knznav' }), false);
});

await check('3. badge chips and filter index', () => {
  const profiles = [
    recordToStoreProfile({ poi_id: 'a', badges: ['power', 'wifi'] }),
    recordToStoreProfile({ poi_id: 'b', badges: ['tax_free'] }),
    recordToStoreProfile({ poi_id: 'c', badges: [] }),
  ];
  assert.deepEqual(presentBadges(profiles), ['wifi', 'tax_free', 'power']);
  assert.deepEqual(presentBadges([]), []);
  const index = badgeIndex(profiles);
  const pois = ['a', 'b', 'c', 'd'].map((id) => poi(id));
  assert.deepEqual(pois.filter((p) => index.get(p.id)?.includes('wifi')).map((p) => p.id), ['a']);
  assert.equal(index.has('c'), false);
});

await check('3b. malformed contact never throws or renders', () => {
  for (const bad of ['https://', 'https://[invalid]', 'https:// spaced', 'http://example.com', 'javascript:alert(1)', 'example.com', '', undefined]) {
    assert.equal(safeHttpsUrl(bad), undefined, String(bad));
    const profile = recordToStoreProfile({ poi_id: 'p', url: bad, badges: [] });
    assert.equal(profile.url, undefined, String(bad));
    assert.equal(storeSections(profile).contact, false, String(bad));
  }
  assert.equal(safeHttpsUrl(' https://Example.com/menu ')?.host, 'example.com');
  assert.equal(recordToStoreProfile({ poi_id: 'p', url: 'https://example.com/a b', badges: [] }).url, 'https://example.com/a%20b');
  for (const bad of ['', '  ', '---', '+', '(tel)', undefined]) {
    assert.equal(dialablePhone(bad), undefined, String(bad));
    assert.equal(storeSections(recordToStoreProfile({ poi_id: 'p', phone: bad, badges: [] })).contact, false, String(bad));
  }
  assert.equal(dialablePhone('+81 (3) 1234-5678'), '+81312345678');
  // Sections read the raw profile too (legacy synthetic stores), so they validate as well.
  assert.equal(storeSections({ poi_id: 'p', url: 'https://', phone: '-' }).contact, false);
});

await check('3c. load feedback and size cap', () => {
  assert.equal(loadedText(1, 'en'), '1 place with rich content');
  assert.equal(loadedText(0, 'en'), '0 places with rich content');
  assert.equal(loadedText(12, 'en'), '12 places with rich content');
  assert.equal(loadedText(1, 'ja'), '1件の店舗情報を読み込みました');
  assert.equal(MAX_SIDECAR_BYTES, 128 << 20, 'matches knz_core::content::MAX_SIDECAR_BYTES');
});

await check('4. hero photo LRU stays within 6 MiB', async () => {
  assert.deepEqual(fitWithin(4000, 3000), { width: 600, height: 450 });
  assert.deepEqual(fitWithin(1600, 900), { width: HERO_MAX_WIDTH, height: HERO_MAX_HEIGHT });
  assert.deepEqual(fitWithin(320, 200), { width: 320, height: 200 });

  const revoked: string[] = [];
  let made = 0;
  const decode = async (bytes: Uint8Array): Promise<HeroPhoto> => {
    const { width, height } = fitWithin(bytes[0] * 100, bytes[1] * 100);
    return { url: `blob:${++made}`, width, height, bytes: width * height * 4 };
  };
  const cache = new HeroPhotoCache(HERO_CACHE_BUDGET_BYTES, decode, (url) => revoked.push(url));
  const big = () => new Uint8Array([16, 9]); // 1600×900 → 800×450 → 1,440,000 B
  for (const key of ['a', 'b', 'c', 'd']) assert.ok(await cache.load(key, big));
  assert.equal(cache.totalBytes, 4 * 1_440_000);
  assert.ok(cache.get('a'), 'touch a: b becomes the oldest');
  await cache.load('e', big);
  assert.ok(cache.totalBytes <= HERO_CACHE_BUDGET_BYTES, `${cache.totalBytes} B over budget`);
  assert.equal(cache.peek('b'), undefined, 'least recently used is evicted first');
  assert.ok(cache.peek('a') && cache.peek('e'));
  assert.deepEqual(revoked, ['blob:2']);

  assert.equal(await cache.load('none', () => null), null);
  assert.equal(await cache.load('empty', () => new Uint8Array()), null);

  // Cleared while decoding: the late photo is revoked, not cached.
  const pending = cache.load('late', big);
  cache.clear();
  assert.equal(await pending, null);
  assert.equal(cache.size, 0);
  assert.equal(cache.totalBytes, 0);
  assert.equal(revoked.length, 2 + 4, 'every entry and the orphan are revoked');
});

if (failures > 0) {
  console.error(`\n${failures} check(s) failed`);
  process.exit(1);
}
console.log('\nAll place-content checks passed.');
