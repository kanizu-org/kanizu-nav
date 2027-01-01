import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { clock } from '../src/lib/clock.ts';

const root = new URL('../src/', import.meta.url);
for (const file of readdirSync(root, { recursive: true, encoding: 'utf8' })) {
  if (!/\.tsx?$/.test(file) || file === 'lib/clock.ts') continue;
  assert.doesNotMatch(readFileSync(new URL(file, root), 'utf8'), /\bDate\s*\.\s*now\s*\(|new\s+Date\s*\(\s*\)/, file);
}
const start = Date.parse('2030-01-01T09:00:00+09:00') - 60_000;
clock.demo(start);
assert.equal(clock.now(), start);
clock.advance(1000);
assert.equal(clock.time().now_unix_ms, start + 1000);
clock.live(92000);
assert.equal(clock.time().clock_offset_ms, 92000);
console.log('check-clock: one clock across src, demo T-60 and live offset OK');
