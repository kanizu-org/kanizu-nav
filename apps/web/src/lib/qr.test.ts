import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { encodeQr, qrToSvgPath, type QrMatrix } from './qr.ts';

const ALIGN_CENTERS: Record<number, number[]> = {
  1: [],
  2: [6, 18],
  3: [6, 22],
  4: [6, 26],
  5: [6, 30],
  6: [6, 34],
  7: [6, 22, 38],
  8: [6, 24, 42],
  9: [6, 26, 46],
  10: [6, 28, 50],
};

function renderPbm(m: QrMatrix, scale = 4, quiet = 4): Buffer {
  const dim = (m.size + quiet * 2) * scale;
  const rows: string[] = [`P1\n${dim} ${dim}\n`];
  for (let py = 0; py < dim; py++) {
    const my = Math.floor(py / scale) - quiet;
    let line = '';
    for (let px = 0; px < dim; px++) {
      const mx = Math.floor(px / scale) - quiet;
      const dark = mx >= 0 && my >= 0 && mx < m.size && my < m.size && m.modules[my * m.size + mx] === 1;
      line += dark ? '1 ' : '0 ';
    }
    rows.push(`${line}\n`);
  }
  return Buffer.from(rows.join(''), 'ascii');
}

function hasZbarimg(): boolean {
  try {
    execFileSync('zbarimg', ['--version'], { stdio: 'ignore' });
    return true;
  } catch {
    return false;
  }
}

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

test('encodeQr places timing-line alignment patterns on V7-10 and rejects >271 B payloads', () => {
  for (const [len, expectedVersion] of [
    [17, 1],
    [32, 2],
    [53, 3],
    [78, 4],
    [106, 5],
    [134, 6],
    [154, 7],
    [192, 8],
    [230, 9],
    [270, 10],
  ] as const) {
    const prefix = 'https://nav.example.invalid/?anchor=A3&to=';
    const payload = len <= prefix.length ? 'A'.repeat(len) : `${prefix}${'p'.repeat(len - prefix.length)}`;
    const m = encodeQr(payload);
    assert.equal(m.version, expectedVersion, `length ${len} should select V${expectedVersion}, got V${m.version}`);
    const centers = ALIGN_CENTERS[m.version];
    const last = centers.length - 1;
    for (let i = 0; i < centers.length; i++) {
      for (let j = 0; j < centers.length; j++) {
        if ((i === 0 && j === 0) || (i === 0 && j === last) || (i === last && j === 0)) continue;
        const cy = centers[i];
        const cx = centers[j];
        for (let dy = -2; dy <= 2; dy++) {
          for (let dx = -2; dx <= 2; dx++) {
            const want = Math.max(Math.abs(dx), Math.abs(dy)) !== 1 ? 1 : 0;
            assert.equal(
              m.modules[(cy + dy) * m.size + (cx + dx)],
              want,
              `V${m.version} alignment (${cx},${cy}) module (${dx},${dy}) mismatch`,
            );
          }
        }
      }
    }
  }

  assert.throws(() => encodeQr('x'.repeat(272)), /too long/i);
});

test('encodeQr round-trip decodes cleanly across Versions 1..10 with zbarimg', { skip: !hasZbarimg() }, () => {
  const dir = mkdtempSync(join(tmpdir(), 'knz-qr-'));
  try {
    const samples: [number, string][] = [
      [1, 'https://a.test/17'], // 17 B -> V1
      [2, 'https://nav.example.invalid/?a=1'], // 32 B -> V2
      [3, 'https://nav.example.invalid/?anchor=A3&to=poi-cafe-01'], // 53 B -> V3
      [4, `https://nav.example.invalid/?anchor=A3&profile=stepfree&to=${'p'.repeat(18)}`], // 78 B -> V4
      [5, `https://nav.example.invalid/?anchor=A3&profile=stepfree&to=${'q'.repeat(46)}`], // 106 B -> V5
      [6, `https://nav.example.invalid/?anchor=A3&profile=stepfree&to=${'r'.repeat(74)}`], // 134 B -> V6
      [7, `https://nav.example.invalid/?anchor=A3&profile=stepfree&to=${'s'.repeat(94)}`], // 154 B -> V7
      [8, `https://nav.example.invalid/?anchor=A3&profile=stepfree&to=${'t'.repeat(132)}`], // 192 B -> V8
      [9, `https://nav.example.invalid/?anchor=A3&profile=stepfree&to=${'u'.repeat(170)}`], // 230 B -> V9
      [10, `https://nav.example.invalid/?anchor=A3&profile=stepfree&to=${'v'.repeat(210)}`], // 270 B -> V10
    ];
    for (const [wantVersion, url] of samples) {
      const m = encodeQr(url);
      assert.equal(m.version, wantVersion, `expected V${wantVersion} for len=${url.length}, got V${m.version}`);
      const pbmPath = join(dir, `v${wantVersion}.pbm`);
      writeFileSync(pbmPath, renderPbm(m));
      const out = execFileSync('zbarimg', ['--raw', '-q', pbmPath], { encoding: 'utf8' }).trim();
      assert.equal(out, url, `V${wantVersion} zbarimg decoded payload mismatch`);
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
