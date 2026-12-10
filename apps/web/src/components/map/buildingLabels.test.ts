import assert from 'node:assert/strict';
import test from 'node:test';
import { buildingLabelText, buildingSpriteSize, fitLogoBox, labelLogo, LOGO_GAP_PT, LOGO_PT } from './buildingLabels.ts';

test('a building name follows the app language and falls back to the other name', () => {
  const both = { label_id: 0, name: { ja: '東タワー', en: 'East Tower' } };
  assert.equal(buildingLabelText(both, 'ja'), '東タワー');
  assert.equal(buildingLabelText(both, 'en'), 'East Tower');
  // Languages the package does not carry read the English name.
  assert.equal(buildingLabelText(both, 'ko'), 'East Tower');
  // Rust fills the missing language with the other; an empty one still falls back here.
  assert.equal(buildingLabelText({ label_id: 1, name: { ja: '', en: 'Annex' } }, 'ja'), 'Annex');
  assert.equal(buildingLabelText({ label_id: 2, name: { ja: '別館', en: '' } }, 'en'), '別館');
  assert.equal(buildingLabelText({ label_id: 3 }, 'en'), '');
});

test('the logo sits to the left of the name and widens the sprite by its edge and gap', () => {
  const [bare, h] = buildingSpriteSize(80, false, 11.5);
  const [withLogo, hLogo] = buildingSpriteSize(80, true, 11.5);
  assert.equal(withLogo - bare, LOGO_PT + LOGO_GAP_PT);
  assert.ok(hLogo >= h && hLogo >= LOGO_PT);
});

test('non-square logos aspect-fit centered inside the logo box', () => {
  assert.deepEqual(fitLogoBox(32, 32, 16), { x: 0, y: 0, w: 16, h: 16 });
  assert.deepEqual(fitLogoBox(64, 32, 16), { x: 0, y: 4, w: 16, h: 8 });
  assert.deepEqual(fitLogoBox(20, 40, 16), { x: 4, y: 0, w: 8, h: 16 });
  assert.deepEqual(fitLogoBox(0, 0, 16), { x: 0, y: 0, w: 16, h: 16 });
});

test('a label without a logo never asks the package for one', async () => {
  let asked = 0;
  const logo = await labelLogo(1n, { label_id: 0, logo: null }, () => {
    asked++;
    return null;
  });
  assert.equal(logo, null);
  assert.equal(asked, 0);
});

test('logo cache evicts older package generations and handles fetch errors gracefully', async () => {
  const prevImage = (globalThis as { Image?: unknown }).Image;
  class StubImage {
    onload: (() => void) | null = null;
    onerror: (() => void) | null = null;
    private _src = '';
    get src() {
      return this._src;
    }
    set src(value: string) {
      this._src = value;
      queueMicrotask(() => this.onload?.());
    }
  }
  (globalThis as { Image?: unknown }).Image = StubImage;
  try {
    let calls = 0;
    const entry = { label_id: 7, logo: 'context/logos/sample.svg' };
    const fetchOk = () => {
      calls++;
      return { logo: { path: entry.logo, mime: 'image/svg+xml', base64: 'PHN2Zy8+' } };
    };
    const img1 = await labelLogo(10n, entry, fetchOk);
    const img1Cached = await labelLogo(10n, entry, fetchOk);
    assert.ok(img1 !== null && img1 === img1Cached);
    assert.equal(calls, 1, 'same generation reuses cached logo');

    const img2 = await labelLogo(11n, entry, fetchOk);
    assert.ok(img2 !== null && img2 !== img1);
    assert.equal(calls, 2, 'new generation evicts prior generation cache');

    const failed = await labelLogo(12n, entry, () => {
      throw new Error('checksum_mismatch');
    });
    assert.equal(failed, null, 'fetch failure resolves to null without throwing');
  } finally {
    if (prevImage === undefined) delete (globalThis as { Image?: unknown }).Image;
    else (globalThis as { Image?: unknown }).Image = prevImage;
  }
});
