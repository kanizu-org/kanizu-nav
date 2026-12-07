import assert from 'node:assert/strict';
import { clock, formatWalk, openState, zoneLabel } from '../src/domain/format.ts';
import type { Lang } from '../src/domain/types.ts';
import { LANGS } from '../src/i18n/lang.ts';
import {
  CATEGORY_LABEL,
  CROWD_LABEL,
  PROFILE_LABEL,
  PROFILE_SHORT,
  STR,
  UNREVIEWED_STRING_KEYS,
  formatStr,
  type StrKey,
} from '../src/i18n/strings.ts';

const BRAND_OR_UNIT_ALLOWLIST = new Set<string>(['appName', 'metres']);
const HAS_HANGUL_RE = /[\uac00-\ud7a3]/;

// 1. Every STR key ships non-blank in all 5 languages and localizes non-brand keys.
const strKeys = Object.keys(STR) as StrKey[];
assert.ok(strKeys.length >= 313, `expected >= 313 STR keys, got ${strKeys.length}`);

for (const key of strKeys) {
  const entry = STR[key];
  for (const lang of LANGS) {
    assert.equal(typeof entry[lang], 'string', `${key}.${lang} must be a string`);
    assert.ok(entry[lang].trim().length > 0, `${key}.${lang} must not be blank`);
  }
  if (!BRAND_OR_UNIT_ALLOWLIST.has(key)) {
    assert.notEqual(entry['zh-Hant'], entry.en, `${key}.zh-Hant must not fall back to en`);
    assert.notEqual(entry['zh-Hans'], entry.en, `${key}.zh-Hans must not fall back to en`);
    assert.notEqual(entry.ko, entry.en, `${key}.ko must not fall back to en`);
    assert.ok(HAS_HANGUL_RE.test(entry.ko), `${key}.ko should contain Hangul: ${entry.ko}`);
  }
}

// 2. Category, profile, and crowd tables ship all 5 languages.
for (const [tableName, table] of [
  ['CATEGORY_LABEL', CATEGORY_LABEL],
  ['PROFILE_LABEL', PROFILE_LABEL],
  ['PROFILE_SHORT', PROFILE_SHORT],
  ['CROWD_LABEL', CROWD_LABEL],
] as const) {
  for (const [k, entry] of Object.entries(table)) {
    for (const lang of LANGS) {
      assert.ok(entry[lang].trim().length > 0, `${tableName}.${k}.${lang} must not be blank`);
    }
    assert.notEqual(entry['zh-Hant'], entry.en, `${tableName}.${k}.zh-Hant must differ from en`);
    assert.notEqual(entry['zh-Hans'], entry.en, `${tableName}.${k}.zh-Hans must differ from en`);
    assert.ok(HAS_HANGUL_RE.test(entry.ko), `${tableName}.${k}.ko should contain Hangul`);
  }
}

// 3. Traditional vs Simplified transit idioms differ where regional conventions diverge.
assert.equal(CATEGORY_LABEL.restroom['zh-Hant'], '廁所');
assert.equal(CATEGORY_LABEL.restroom['zh-Hans'], '洗手间');
assert.equal(CATEGORY_LABEL.restroom.ko, '화장실');
assert.equal(CATEGORY_LABEL.elevator['zh-Hant'], '電梯');
assert.equal(CATEGORY_LABEL.elevator['zh-Hans'], '电梯');
assert.equal(CATEGORY_LABEL.gate['zh-Hant'], '驗票閘門');
assert.equal(CATEGORY_LABEL.gate['zh-Hans'], '检票闸机');
assert.equal(CATEGORY_LABEL.locker['zh-Hant'], '寄物櫃');
assert.equal(CATEGORY_LABEL.locker['zh-Hans'], '寄存柜');
assert.equal(CATEGORY_LABEL.platform['zh-Hant'], '月台');
assert.equal(CATEGORY_LABEL.platform['zh-Hans'], '站台');

// 4. Parameterized formatting works in all 5 languages with zero leftover tokens.
for (const lang of LANGS) {
  const cases = [
    formatStr('explodeLimited', lang, { n: 6, k: '1.5' }),
    formatStr('floorsGap', lang, { a: '2F', b: 'B1F' }),
    formatStr('countLabelOne', lang, { count: 1 }),
    formatStr('countLabelOther', lang, { count: 4 }),
    formatStr('formatMinutes', lang, { m: 3 }),
    formatStr('formatRemaining', lang, { time: formatStr('formatMinutes', lang, { m: 3 }) }),
    formatStr('formatArrival', lang, { hhmm: '14:25' }),
    formatStr('rerouteOfferDelta', lang, { sign: '+', mins: 2 }),
    formatStr('wrongFloorHeadline', lang, { observed: '2F', expected: '1F' }),
    formatStr('switchToFloorLabel', lang, { floor: '1F' }),
    formatStr('rerouteFromFloorLabel', lang, { floor: '2F' }),
    formatStr('elevatorWaitPrompt', lang, { seconds: 45 }),
    formatStr('wrongStopBadge', lang, { observed: '2F', target: 'B1F' }),
    formatStr('arrivedOnFloor', lang, { floor: '2F' }),
    formatStr('rerouteNoticeVia', lang, { blocked: 'EV-A', via: 'EV-B' }),
    formatStr('rerouteNoticeAlt', lang, { blocked: 'EV-A' }),
    formatStr('reroutingAroundToast', lang, { id: 'EV-A' }),
    formatStr('simOutageToast', lang, { id: 'EV-A' }),
    formatWalk(180, lang),
    formatWalk(10, lang),
    clock('25:15', lang),
  ];
  for (const s of cases) {
    assert.ok(s.trim().length > 0, `empty formatted output for ${lang}`);
    assert.ok(!s.includes('{') && !s.includes('}'), `unsubstituted placeholder in ${lang}: ${s}`);
  }
}

// 5. Domain helpers produce full 5-language L10n objects.
const open = openState({ open: '07:00', close: '22:00' }, new Date(2026, 0, 1, 10, 0));
assert.ok(open);
for (const lang of LANGS) {
  assert.ok((open.label[lang] ?? '').trim().length > 0, `openState missing ${lang}`);
  assert.ok((zoneLabel({ zone: 'paid' })[lang] ?? '').trim().length > 0, `zoneLabel paid missing ${lang}`);
  assert.ok((zoneLabel({ zone: 'unpaid' })[lang] ?? '').trim().length > 0, `zoneLabel unpaid missing ${lang}`);
}

// 6. Q8 debug-only unreviewed list is populated in non-production contexts and never marks ja/en.
const unreviewedEntries = Object.entries(UNREVIEWED_STRING_KEYS);
assert.ok(unreviewedEntries.length >= strKeys.length, 'expected Q8 unreviewed list populated in dev/test');
const validLangs = new Set<Lang>(LANGS);
for (const [key, langs] of unreviewedEntries) {
  assert.ok(langs.length > 0, `unreviewed ${key} must list at least one language`);
  for (const lang of langs) {
    assert.ok(validLangs.has(lang), `invalid unreviewed lang ${lang} on ${key}`);
    assert.notEqual(lang, 'ja', `ja should not be unreviewed on ${key}`);
    assert.notEqual(lang, 'en', `en should not be unreviewed on ${key}`);
  }
}

console.log(`OK: Web 5-language string parity passed (${strKeys.length} keys × ${LANGS.length} languages, ${unreviewedEntries.length} Q8 entries).`);
