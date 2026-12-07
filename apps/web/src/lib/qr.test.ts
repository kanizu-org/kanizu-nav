import assert from 'node:assert/strict';
import test from 'node:test';
import { encodeQr, qrToSvgPath } from './qr.ts';

test('encodeQr produces valid finder patterns, sizing, and SVG paths for HTTPS anchor URLs', () => {
  const shortUrl = 'https://nav.example.invalid/?anchor=A3&to=poi-cafe';
  const m = encodeQr(shortUrl);
  assert.ok(m.version >= 2 && m.version <= 10);
  assert.equal(m.size, 17 + m.version * 4);
  assert.equal(m.modules.length, m.size * m.size);

  // Verify 7x7 finder cores at top-left, top-right, bottom-left.
  const at = (x: number, y: number) => m.modules[y * m.size + x];
  for (const [ox, oy] of [
    [0, 0],
    [m.size - 7, 0],
    [0, m.size - 7],
  ]) {
    assert.equal(at(ox, oy), 1);
    assert.equal(at(ox + 6, oy + 6), 1);
    assert.equal(at(ox + 3, oy + 3), 1);
    assert.equal(at(ox + 1, oy + 1), 0);
  }
  // Dark module at (8, size - 8)
  assert.equal(at(8, m.size - 8), 1);

  const path = qrToSvgPath(m, 2);
  assert.ok(path.startsWith('M2,2h7v1h-7z'), `unexpected path prefix: ${path.slice(0, 32)}`);
  assert.ok(path.length > 200);
});

test('encodeQr scales cleanly across versions 1..10 including V7+ version info', () => {
  const v1 = encodeQr('A3');
  assert.equal(v1.version, 1);
  assert.equal(v1.size, 21);

  const longUrl = `https://nav.example.invalid/station/demo/anchor?bundle=synthetic&anchor=node:123456&to=${'p'.repeat(110)}`;
  const v7Plus = encodeQr(longUrl);
  assert.ok(v7Plus.version >= 7 && v7Plus.version <= 10, `expected V7..10, got V${v7Plus.version}`);
  assert.equal(v7Plus.modules.length, v7Plus.size * v7Plus.size);
});
