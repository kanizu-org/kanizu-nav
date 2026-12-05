// Holds the console's pure logic to the gateway's behaviour: which outage
// override is in force, how audit entries read in both languages, and which
// operator tokens are fit to forward.
//
//   npm run test:logic

import assert from 'node:assert/strict';

import { auditDetails, auditSummary } from '../src/lib/audit-describe.ts';
import { activeOutages } from '../src/lib/overrides.ts';
import { proxiedContentType } from '../src/lib/server/content-type.ts';
import { isPlainToken } from '../src/lib/server/gateway-env.ts';
import { translate, type Lang } from '../src/lib/strings.ts';
import type { AuditEntry, EmergencyOverride } from '../src/lib/types.ts';

let checked = 0;
const check = (what: string, run: () => void) => {
  try {
    run();
  } catch (error) {
    console.error(`FAIL ${what}\n${error instanceof Error ? error.message : String(error)}`);
    process.exit(1);
  }
  checked += 1;
};

// ── Outage precedence, as in nav-gateway's `overlay::build` ────────────
const NOW = 1_000_000;
const outage = (id: string, created: number, status: 'out_of_service' | 'operational', extra: Partial<EmergencyOverride> = {}): EmergencyOverride =>
  ({
    kind: 'outage',
    asset_id: 'shaft-0',
    status,
    id,
    station_id: 'aoba-north',
    reason: id,
    actor: 'ops',
    created_at_ms: created,
    expires_at_ms: NOW + 60_000,
    cleared_at_ms: null,
    cleared_by: null,
    ...extra,
  }) as EmergencyOverride;
const ids = (overrides: EmergencyOverride[], assetId = 'shaft-0') => activeOutages(overrides, assetId, NOW).map((item) => item.id);

check('an outage stays in force under a newer all-clear', () => {
  assert.deepEqual(ids([outage('ovr-clear', 20, 'operational'), outage('ovr-out', 10, 'out_of_service')]), ['ovr-out']);
});
check('every active outage is returned, newest first, whatever order they are listed in', () => {
  const both = [outage('ovr-a', 10, 'out_of_service'), outage('ovr-b', 30, 'out_of_service'), outage('ovr-clear', 20, 'operational')];
  assert.deepEqual(ids(both), ['ovr-b', 'ovr-a']);
  assert.deepEqual(ids(both.toReversed()), ['ovr-b', 'ovr-a']);
});
check('cleared, expired and other-asset outages are not in force', () => {
  const none = [
    outage('ovr-cleared', 10, 'out_of_service', { cleared_at_ms: 500 }),
    outage('ovr-expired', 10, 'out_of_service', { expires_at_ms: NOW }),
    outage('ovr-other', 10, 'out_of_service', { asset_id: 'shaft-1' } as Partial<EmergencyOverride>),
    outage('ovr-clear', 20, 'operational'),
  ];
  assert.deepEqual(ids(none), []);
  assert.deepEqual(ids(none, 'shaft-1'), ['ovr-other']);
});

// ── Audit entries, in both languages ───────────────────────────────────
const entry = (action: string, detail: Record<string, unknown>): AuditEntry => ({
  seq: 1,
  at_ms: 0,
  actor: 'ops',
  action,
  station_id: 'aoba-north',
  detail,
  prev_hash: '',
  hash: '',
});
const summary = (item: AuditEntry, lang: Lang) =>
  auditSummary(item, (key, vars) => translate(lang, key, vars), lang)
    .map((fact) => `${fact.label}: ${fact.value}`)
    .join(' | ');
const details = (item: AuditEntry, lang: Lang) =>
  auditDetails(item, (key, vars) => translate(lang, key, vars), lang)
    .map((fact) => `${fact.label}: ${fact.value}`)
    .join(' | ');

check('a publish refused at the gate says so, with the RMS', () => {
  const refused = entry('publish.refused', { code: 'alignment_gate_failed', rms_mm: 1432 });
  assert.equal(summary(refused, 'en'), 'Cause: RMS above 1.0 m gate | RMS: 1.432 m');
  assert.equal(summary(refused, 'ja'), '原因: RMS が 1.0 m 基準を超過 | RMS: 1.432 m');
  assert.equal(details(refused, 'ja'), '原因: RMS が 1.0 m 基準を超過 | RMS: 1.432 m');
});
check('every refusal the gateway audits has words in both languages', () => {
  for (const code of ['alignment_gate_failed', 'no_alignment', 'no_package', 'no_upstream_data', 'package_refused', 'invalid_request']) {
    for (const lang of ['en', 'ja'] as const) {
      const line = summary(entry('publish.refused', { code }), lang);
      assert.ok(line.length > 0 && !line.includes(code) && !line.includes('{'), `${code} in ${lang}: "${line}"`);
    }
  }
});
check('a refusal code the console does not know is shown as it is', () => {
  assert.equal(summary(entry('publish.refused', { code: 'brand_new_code' }), 'en'), 'Cause: brand_new_code');
});
check('a crowding multiplier is read back from its percentage', () => {
  const crowding = entry('override.created', {
    kind: 'congestion',
    level_id: 'B1',
    multiplier_pct: 160,
    override_id: 'ovr-1',
    reason: 'Event',
    ttl_seconds: 7200,
  });
  assert.equal(summary(crowding, 'en'), 'Level: B1 | Multiplier: ×1.6 | Expires after: 2 h');
  assert.match(summary(crowding, 'ja'), /^レベル: B1 \| 倍率: ×1\.6 \| 有効期間: /);
  assert.ok(!details(crowding, 'en').includes('multiplier pct'));
  assert.match(details(entry('override.created', { multiplier_pct: 125 }), 'en'), /×1\.25/);
});

// ── Operator tokens ────────────────────────────────────────────────────
check('only a plain token is forwarded to the gateway', () => {
  assert.ok(isPlainToken('ops_3f9a-TOKEN.value~1'));
  for (const bad of ['', 'two words', 'line\nbreak', 'tab\there', 'トークン', 'semi;colon', 'quo"te', 'back\\slash', 'com,ma', 'nul\0', 'x'.repeat(513)]) {
    assert.ok(!isPlainToken(bad), JSON.stringify(bad));
  }
  // The ones that would otherwise throw out of the proxy as a 500.
  for (const fatal of ['line\nbreak', 'トークン', 'nul\0']) assert.throws(() => new Headers().set('authorization', `Bearer ${fatal}`), TypeError);
});

// ── Proxied content types ──────────────────────────────────────────────
check('the proxy relays data types and never a renderable document', () => {
  assert.equal(proxiedContentType(null), null);
  assert.deepEqual(proxiedContentType('application/json'), { contentType: 'application/json; charset=utf-8', attachment: false });
  assert.deepEqual(proxiedContentType('Application/Problem+JSON; charset=UTF-8'), { contentType: 'application/problem+json; charset=utf-8', attachment: false });
  assert.deepEqual(proxiedContentType('application/vnd.kanizu.knznav+zip'), { contentType: 'application/vnd.kanizu.knznav+zip', attachment: false });
  assert.deepEqual(proxiedContentType('text/plain'), { contentType: 'text/plain; charset=utf-8', attachment: false });
  for (const dangerous of ['text/html', 'TEXT/HTML; charset=utf-8', 'image/svg+xml', 'application/xhtml+xml', 'text/xml', 'application/javascript', 'text/html;x=application/json', '']) {
    assert.deepEqual(proxiedContentType(dangerous), { contentType: 'application/octet-stream', attachment: true }, dangerous);
  }
});

console.log(`console logic holds: ${checked} checks`);
