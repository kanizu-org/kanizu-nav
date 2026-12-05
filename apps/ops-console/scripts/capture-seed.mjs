#!/usr/bin/env node
// Captures the seeded-preview snapshot from a running *demo* gateway:
//
//   NAV_GATEWAY_DEMO=1 cargo run -p nav-gateway
//   npm run capture:seed
//
// The demo gateway serves synthetic stations only. Refuses any gateway that
// is not in demo mode, so real station data can never be written here.

import { writeFile } from 'node:fs/promises';

const origin = (process.env.GATEWAY_URL ?? 'http://127.0.0.1:8787').replace(/\/+$/, '');
const token = process.env.GATEWAY_TOKEN ?? 'stanavi-demo-ops-token';
const out = new URL('../src/lib/preview/seed.json', import.meta.url);

async function admin(path) {
  const response = await fetch(`${origin}/api/admin${path}`, { headers: { authorization: `Bearer ${token}` } });
  if (!response.ok) throw new Error(`GET /api/admin${path} → ${response.status}`);
  return response.json();
}

async function cdn(path) {
  const response = await fetch(`${origin}/cdn/${path}`);
  if (!response.ok) throw new Error(`GET /cdn/${path} → ${response.status}`);
  return { text: await response.text(), etag: response.headers.get('etag'), cacheControl: response.headers.get('cache-control') };
}

const drill = await fetch(`${origin}/api/admin/demo/upstream`, { headers: { authorization: `Bearer ${token}` } });
if (!drill.ok) {
  console.error(`${origin} is not a demo gateway (no mock upstream). The preview seed is captured from demo mode only.`);
  process.exit(1);
}

const stations = await admin('/stations');
const seed = {
  captured_at_ms: Date.now(),
  session: await admin('/session'),
  stations,
  details: {},
  alignments: {},
  overrides: {},
  overlays: {},
  audit: [],
  catalog: await cdn('catalog.json'),
};
for (const { station } of stations.stations) {
  seed.details[station.id] = await admin(`/stations/${station.id}`);
  seed.alignments[station.id] = await admin(`/stations/${station.id}/alignment`);
  seed.overrides[station.id] = (await admin(`/stations/${station.id}/overrides`)).overrides;
  seed.overlays[station.id] = JSON.parse((await cdn(`stations/${station.id}/overlay.json`)).text);
}
seed.audit = (await admin('/audit?limit=500')).entries;

await writeFile(out, `${JSON.stringify(seed, null, 1)}\n`);
console.log(`wrote ${out.pathname}: ${stations.stations.length} stations, ${seed.audit.length} audit entries`);
