#!/usr/bin/env node
// The console uses the Sta.Navi design tokens verbatim. This fails if its
// copy has drifted from the source of truth in apps/web.

import { readFile } from 'node:fs/promises';

const read = (path) => readFile(new URL(path, import.meta.url), 'utf8');
const [ours, theirs] = await Promise.all([read('../src/styles/tokens.css'), read('../../web/src/styles/tokens.css')]);
if (ours !== theirs) {
  console.error('src/styles/tokens.css differs from apps/web/src/styles/tokens.css. Copy it across; console-only tokens belong in src/styles/ops.css.');
  process.exit(1);
}
console.log('tokens.css matches apps/web');
