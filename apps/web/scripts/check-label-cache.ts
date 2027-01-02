/**
 * Unit tests for `LabelBitmapCache`, `DOT_PALETTE`, and label flag/tier bit masking.
 * Run: `npm --prefix apps/web run test:labels`
 */
import assert from 'node:assert/strict';
import { commitRenderedLabel, DOT_PALETTE, dotColor, labelFontFamily, LabelBitmapCache, MAX_LABEL_CACHE_BYTES, placeLabelCacheKey } from '../src/components/map/labelCache.ts';
import {
  DEGRADE,
  LABEL_DEGRADE_MASK,
  LABEL_DEGRADE_SHIFT,
  LABEL_FLOOR_TAG,
  LABEL_LEAVING,
  LABEL_ROUTE_FLOOR,
  LABEL_SIDE_MASK,
  LABEL_SIDE_SHIFT,
  LABEL_TIER_MASK,
  SIDE,
} from '../src/wasm/types.ts';

class MockBitmap {
  closed = false;
  readonly width: number;
  readonly height: number;
  constructor(width = 64, height = 32) {
    this.width = width;
    this.height = height;
  }
  close(): void {
    this.closed = true;
  }
}

const asBitmap = (m: MockBitmap): ImageBitmap => m as unknown as ImageBitmap;

// 1. Strict <= 4 MiB LRU eviction
const cache = new LabelBitmapCache();
assert.equal(MAX_LABEL_CACHE_BYTES, 4 * 1024 * 1024);
cache.invalidateIfNeeded(1n, 'light', 'ja', 200);

const oneMiB = 1024 * 1024;
const b1 = new MockBitmap();
const b2 = new MockBitmap();
const b3 = new MockBitmap();
const b4 = new MockBitmap();
const b5 = new MockBitmap();

cache.set('k1', asBitmap(b1), oneMiB);
cache.set('k2', asBitmap(b2), oneMiB);
cache.set('k3', asBitmap(b3), oneMiB);
cache.set('k4', asBitmap(b4), oneMiB);
assert.equal(cache.currentSize(), 4 * oneMiB);

// Touch k1 so k2 becomes LRU
assert.equal(cache.get('k1'), asBitmap(b1));
cache.set('k5', asBitmap(b5), oneMiB);

assert.ok(cache.currentSize() <= MAX_LABEL_CACHE_BYTES, 'cache must stay <= 4 MiB');
assert.equal(b1.closed, false, 'MRU k1 must stay open');
assert.equal(b2.closed, true, 'LRU k2 must be evicted and closed');
assert.equal(cache.get('k2'), undefined);
assert.equal(cache.get('k5'), asBitmap(b5));

// 2. Overwrite byte accounting & old bitmap close (N3)
const b5Replacement = new MockBitmap();
const beforeOverwrite = cache.currentSize();
cache.set('k5', asBitmap(b5Replacement), 512 * 1024);
assert.equal(b5.closed, true, 'replaced bitmap must be closed');
assert.equal(cache.currentSize(), beforeOverwrite - oneMiB + 512 * 1024, 'overwrite must subtract old bytes');
assert.equal(cache.get('k5'), asBitmap(b5Replacement));

// 3. Invalidation on packageGeneration / theme / locale / dpr
cache.invalidateIfNeeded(2n, 'light', 'ja', 200);
assert.equal(cache.currentSize(), 0);
assert.equal(cache.size(), 0);
assert.equal(b5Replacement.closed, true, 'invalidation must close all bitmaps');

const b6 = new MockBitmap();
cache.set('k6', asBitmap(b6), 1024);
cache.invalidateIfNeeded(2n, 'dark', 'ja', 200);
assert.equal(cache.size(), 0);
assert.equal(b6.closed, true);

// 3b. Context guard (`matchesContext`) rejects stale async completions without wiping active entries (N2)
assert.equal(cache.matchesContext(2n, 'dark', 'ja', 200), true);
assert.equal(cache.matchesContext(1n, 'dark', 'ja', 200), false, 'stale generation must not match');
assert.equal(cache.matchesContext(2n, 'light', 'ja', 200), false, 'stale theme must not match');
assert.equal(cache.matchesContext(2n, 'dark', 'en', 200), false, 'stale locale must not match');
assert.equal(cache.matchesContext(2n, 'dark', 'ja', 100), false, 'stale dpr must not match');

const activeBitmap = new MockBitmap();
cache.set('active', asBitmap(activeBitmap), 1024);
const staleBitmap = new MockBitmap();
if (!cache.matchesContext(1n, 'light', 'ja', 200)) {
  staleBitmap.close();
} else {
  cache.set('stale', asBitmap(staleBitmap), 1024);
}
assert.equal(staleBitmap.closed, true, 'stale async bitmap must be closed');
assert.equal(cache.get('stale'), undefined, 'stale async bitmap must not be inserted');
assert.equal(cache.get('active'), asBitmap(activeBitmap), 'active cache entries must remain untouched');
cache.clear();

// 4. Oversized entry rejected & closed
const huge = new MockBitmap();
cache.set('huge', asBitmap(huge), MAX_LABEL_CACHE_BYTES + 4);
assert.equal(huge.closed, true);
assert.equal(cache.currentSize(), 0);

// 5. DotPalette maps transit & information without emergency red (N2)
for (const cat of ['exit', 'gate', 'platform', 'elevator', 'escalator', 'stairs', 'ticketing', 'bus', 'taxi', 'information']) {
  assert.equal(dotColor(cat), '#197982', `${cat} must map to transit teal`);
}
for (const cat of ['first_aid', 'aed']) {
  assert.equal(dotColor(cat), '#C8321F', `${cat} must map to emergency red`);
}
assert.equal(DOT_PALETTE.food, '#8A6D3B');
assert.equal(dotColor('restroom'), '#5A6B78');
assert.equal(dotColor(undefined), '#5A6B78');

// 6. Tier masking & post-shift constants (B4, N1)
const packedTier = 1 | (SIDE.BOTTOM << LABEL_SIDE_SHIFT);
assert.equal(packedTier & LABEL_TIER_MASK, 1);
assert.equal((packedTier & LABEL_SIDE_MASK) >> LABEL_SIDE_SHIFT, SIDE.BOTTOM);

const packedFlags = LABEL_FLOOR_TAG | (DEGRADE.ICON << LABEL_DEGRADE_SHIFT) | LABEL_LEAVING | LABEL_ROUTE_FLOOR;
assert.equal((packedFlags & LABEL_DEGRADE_MASK) >> LABEL_DEGRADE_SHIFT, DEGRADE.ICON);
assert.notEqual(packedFlags & LABEL_LEAVING, 0);
assert.notEqual(packedFlags & LABEL_ROUTE_FLOOR, 0);

// 7. Language switch en -> ko while a place label is still being drawn leaves no English label in cache or drawn set
{
  const langCache = new LabelBitmapCache();
  const gen = 7n;
  const theme = 'light';
  const dpr = 200;

  // Frame 1 (en): label 10 is already cached; label 11 starts drawing asynchronously in English.
  langCache.invalidateIfNeeded(gen, theme, 'en', dpr);
  const enKey10 = placeLabelCacheKey('evolved', 'en', 10, DEGRADE.FULL, false, 1);
  const enKey11 = placeLabelCacheKey('evolved', 'en', 11, DEGRADE.FULL, false, 1);
  const enBitmap10 = new MockBitmap();
  assert.equal(commitRenderedLabel(langCache, gen, theme, 'en', dpr, enKey10, { bitmap: asBitmap(enBitmap10), bytes: 1024, widthPt: 64, heightPt: 20 }), true);

  let finishEn11!: (bitmap: MockBitmap) => void;
  const pendingEn11 = new Promise<MockBitmap>((resolve) => {
    finishEn11 = resolve;
  });

  // Switch language to Korean while label 11 is still being drawn in English.
  langCache.invalidateIfNeeded(gen, theme, 'ko', dpr);
  assert.equal(enBitmap10.closed, true, 'previously cached English label must be closed on en -> ko switch');
  assert.equal(langCache.size(), 0, 'en -> ko switch must empty the cache');

  // Frame 2 (ko): start drawing Korean label 11; its key must not collide with the pending English key.
  const koKey11 = placeLabelCacheKey('evolved', 'ko', 11, DEGRADE.FULL, false, 1);
  assert.notEqual(koKey11, enKey11, 'place label cache keys must include language');
  const koBitmap11 = new MockBitmap();

  // Stale English render finishes AFTER the switch to Korean.
  const staleEn11 = new MockBitmap();
  finishEn11(staleEn11);
  await pendingEn11.then((bmp) => {
    const committed = commitRenderedLabel(langCache, gen, theme, 'en', dpr, enKey11, {
      bitmap: asBitmap(bmp),
      bytes: 1024,
      widthPt: 64,
      heightPt: 20,
    });
    assert.equal(committed, false, 'stale English render must not commit after en -> ko switch');
  });
  assert.equal(staleEn11.closed, true, 'stale English bitmap must be closed');
  assert.equal(langCache.getEntry(enKey11), undefined, 'no English label may remain in cache');
  assert.equal(langCache.getEntry(enKey10), undefined, 'old cached English label must stay absent');

  // Korean render finishes and commits cleanly; only the Korean bitmap is available to draw on the map.
  assert.equal(commitRenderedLabel(langCache, gen, theme, 'ko', dpr, koKey11, { bitmap: asBitmap(koBitmap11), bytes: 1024, widthPt: 64, heightPt: 20 }), true);
  assert.equal(langCache.size(), 1);
  assert.equal(langCache.get(koKey11), asBitmap(koBitmap11));
  assert.equal(langCache.get(enKey11), undefined);
  assert.equal(koBitmap11.closed, false);
  langCache.clear();
}

// 8. Labels use the face of the active preset, and a preset switch never reuses the other preset's bitmap
{
  assert.match(labelFontFamily('evolved'), /^"M PLUS 2", "Noto Sans JP",/);
  assert.match(labelFontFamily('reference'), /^"Noto Sans JP",/);
  assert.doesNotMatch(labelFontFamily('reference'), /M PLUS/);
  assert.notEqual(placeLabelCacheKey('evolved', 'ja', 10, DEGRADE.FULL, false, 1), placeLabelCacheKey('reference', 'ja', 10, DEGRADE.FULL, false, 1));
}

console.log('check-label-cache: all assertions passed');
