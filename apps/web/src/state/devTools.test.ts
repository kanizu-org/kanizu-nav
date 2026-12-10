import assert from 'node:assert/strict';
import { test } from 'node:test';
import { devToolsEnabled } from './devTools.ts';

test('production builds hide dev tools by default', () => {
  assert.equal(devToolsEnabled('', { DEV: false }), false);
  assert.equal(devToolsEnabled('?bundle=synthetic&lang=en', { DEV: false }), false);
  assert.equal(devToolsEnabled('?dev=0', { DEV: false }), false);
  assert.equal(devToolsEnabled('?dev=true', { DEV: false }), false);
});

test('?dev=1 opts a production build in', () => {
  assert.equal(devToolsEnabled('?dev=1', { DEV: false }), true);
  assert.equal(devToolsEnabled('?bundle=synthetic&dev=1', undefined), true);
});

test('dev builds always show dev tools', () => {
  assert.equal(devToolsEnabled('', { DEV: true }), true);
});
