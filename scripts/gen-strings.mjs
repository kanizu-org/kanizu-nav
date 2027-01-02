#!/usr/bin/env node
/**
 * Deterministic 5-language UI string table generator for Web, Android, and iOS.
 *
 * Reads:  i18n/strings.json
 *         i18n/licences.json
 * Writes: apps/web/src/i18n/strings.ts
 *         apps/android/app/src/main/kotlin/dev/kanizu/nav/i18n/Strings.kt
 *         apps/ios/StaNavi/I18n/Strings.swift
 *         apps/web/src/data/licences.json
 *         apps/android/app/src/main/resources/licences.json
 *         apps/ios/StaNavi/Resources/licences.json
 *
 * Usage:
 *   node scripts/gen-strings.mjs          # regenerate all 3 shell string files & sync licences.json
 *   node scripts/gen-strings.mjs --check  # validate i18n/strings.json & verify strings + licences are in sync
 */

import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const __filename = fileURLToPath(import.meta.url);
const __dirname = path.dirname(__filename);
const REPO_ROOT = path.resolve(__dirname, '..');

const SOURCE_PATH = path.join(REPO_ROOT, 'i18n', 'strings.json');
const WEB_OUT = path.join(REPO_ROOT, 'apps', 'web', 'src', 'i18n', 'strings.ts');
const ANDROID_OUT = path.join(REPO_ROOT, 'apps', 'android', 'app', 'src', 'main', 'kotlin', 'dev', 'kanizu', 'nav', 'i18n', 'Strings.kt');
const IOS_OUT = path.join(REPO_ROOT, 'apps', 'ios', 'StaNavi', 'I18n', 'Strings.swift');

const LICENCES_SOURCE_PATH = path.join(REPO_ROOT, 'i18n', 'licences.json');
const LICENCES_OUTPUTS = [
  path.join(REPO_ROOT, 'apps', 'web', 'src', 'data', 'licences.json'),
  path.join(REPO_ROOT, 'apps', 'android', 'app', 'src', 'main', 'resources', 'licences.json'),
  path.join(REPO_ROOT, 'apps', 'ios', 'StaNavi', 'Resources', 'licences.json'),
];

const LANGS = ['ja', 'en', 'zh-Hant', 'zh-Hans', 'ko'];
const VALID_TARGETS = new Set(['web', 'android', 'ios']);
const VALID_PARAM_TYPES = new Set(['int', 'string']);
const PLACEHOLDER_RE = /\{([a-zA-Z_][a-zA-Z0-9_]*)\}/g;

const KOTLIN_LANG = {
  ja: 'Lang.Ja',
  en: 'Lang.En',
  'zh-Hant': 'Lang.ZhHant',
  'zh-Hans': 'Lang.ZhHans',
  ko: 'Lang.Ko',
};

const SWIFT_LANG = {
  ja: '.ja',
  en: '.en',
  'zh-Hant': '.zhHant',
  'zh-Hans': '.zhHans',
  ko: '.ko',
};

const HEADER = [
  '// GENERATED FROM i18n/strings.json — DO NOT EDIT BY HAND',
  '// Regenerate with: node scripts/gen-strings.mjs',
].join('\n');

function extractPlaceholders(text) {
  const names = [];
  for (const match of text.matchAll(PLACEHOLDER_RE)) {
    names.push(match[1]);
  }
  return names.sort();
}

function validateEntry(section, key, entry, errors, { expectParams = true } = {}) {
  if (!entry || typeof entry !== 'object') {
    errors.push(`${section}.${key}: entry must be an object`);
    return;
  }

  const placeholderSets = new Map();
  for (const lang of LANGS) {
    const val = entry[lang];
    if (typeof val !== 'string') {
      errors.push(`${section}.${key}: missing language "${lang}"`);
      continue;
    }
    if (val.trim().length === 0) {
      errors.push(`${section}.${key}.${lang}: string must not be blank`);
      continue;
    }
    placeholderSets.set(lang, extractPlaceholders(val));
  }

  if (placeholderSets.size === LANGS.length) {
    const base = placeholderSets.get('ja').join(',');
    for (const lang of LANGS.slice(1)) {
      const current = placeholderSets.get(lang).join(',');
      if (current !== base) {
        errors.push(
          `${section}.${key}: placeholder mismatch between ja ([${base}]) and ${lang} ([${current}])`,
        );
      }
    }
  }

  if (expectParams && entry.params != null) {
    if (!Array.isArray(entry.params)) {
      errors.push(`${section}.${key}: params must be an array`);
    } else {
      const declared = new Set();
      for (const p of entry.params) {
        if (!p || typeof p.name !== 'string' || !VALID_PARAM_TYPES.has(p.type)) {
          errors.push(`${section}.${key}: invalid param descriptor ${JSON.stringify(p)}`);
          continue;
        }
        if (declared.has(p.name)) {
          errors.push(`${section}.${key}: duplicate param "${p.name}"`);
        }
        declared.add(p.name);
      }
      const actual = new Set(placeholderSets.get('ja') ?? []);
      for (const name of declared) {
        if (!actual.has(name)) {
          errors.push(`${section}.${key}: declared param "{${name}}" not found in template`);
        }
      }
      for (const name of actual) {
        if (!declared.has(name)) {
          errors.push(`${section}.${key}: placeholder "{${name}}" missing from params`);
        }
      }
    }
  } else if (expectParams) {
    const actual = placeholderSets.get('ja') ?? [];
    if (actual.length > 0) {
      errors.push(`${section}.${key}: template has placeholders [${actual.join(', ')}] but no params array`);
    }
  }

  if (entry.targets != null) {
    if (!Array.isArray(entry.targets) || entry.targets.length === 0) {
      errors.push(`${section}.${key}: targets must be a non-empty array`);
    } else {
      for (const t of entry.targets) {
        if (!VALID_TARGETS.has(t)) {
          errors.push(`${section}.${key}: invalid target "${t}"`);
        }
      }
    }
  }

  if (entry._unreviewed != null) {
    if (!Array.isArray(entry._unreviewed)) {
      errors.push(`${section}.${key}: _unreviewed must be an array`);
    } else {
      const seen = new Set();
      for (const lang of entry._unreviewed) {
        if (!LANGS.includes(lang)) {
          errors.push(`${section}.${key}: invalid _unreviewed language "${lang}"`);
        } else if (seen.has(lang)) {
          errors.push(`${section}.${key}: duplicate _unreviewed language "${lang}"`);
        }
        seen.add(lang);
      }
    }
  }
}

function validateCatalog(data) {
  const errors = [];
  if (!data || typeof data !== 'object') {
    return ['Root JSON must be an object'];
  }
  if (!Array.isArray(data.languages) || data.languages.join(',') !== LANGS.join(',')) {
    errors.push(`languages must be [${LANGS.join(', ')}]`);
  }

  for (const section of ['strings', 'categories', 'profiles', 'profilesShort', 'crowd']) {
    if (!data[section] || typeof data[section] !== 'object') {
      errors.push(`Missing top-level section "${section}"`);
    }
  }
  if (errors.length > 0) return errors;

  const symbolsByTarget = {
    web: new Set(),
    android: new Set(),
    ios: new Set(),
  };

  for (const [key, entry] of Object.entries(data.strings)) {
    validateEntry('strings', key, entry, errors, { expectParams: true });
    if (Array.isArray(entry?.targets)) {
      for (const target of entry.targets) {
        const sym = entry.symbols?.[target] ?? key;
        if (symbolsByTarget[target].has(sym)) {
          errors.push(`strings.${key}: duplicate ${target} symbol "${sym}"`);
        }
        symbolsByTarget[target].add(sym);
      }
    }
  }

  for (const [key, entry] of Object.entries(data.categories)) {
    validateEntry('categories', key, entry, errors, { expectParams: false });
  }
  for (const [key, entry] of Object.entries(data.profiles)) {
    validateEntry('profiles', key, entry, errors, { expectParams: false });
  }
  for (const [key, entry] of Object.entries(data.profilesShort)) {
    validateEntry('profilesShort', key, entry, errors, { expectParams: false });
  }
  for (const [key, entry] of Object.entries(data.crowd)) {
    validateEntry('crowd', key, entry, errors, { expectParams: false });
  }

  return errors;
}

function tsStr(value) {
  return (
    "'" +
    value
      .replace(/\\/g, '\\\\')
      .replace(/'/g, "\\'")
      .replace(/\n/g, '\\n')
      .replace(/\r/g, '\\r')
      .replace(/\t/g, '\\t') +
    "'"
  );
}

function ktStr(value, params = []) {
  let escaped = value
    .replace(/\\/g, '\\\\')
    .replace(/"/g, '\\"')
    .replace(/\$/g, '\\$')
    .replace(/\n/g, '\\n')
    .replace(/\r/g, '\\r')
    .replace(/\t/g, '\\t');
  for (const p of params) {
    escaped = escaped.replaceAll(`{${p.name}}`, `\${${p.name}}`);
  }
  return `"${escaped}"`;
}

function swiftStr(value, params = []) {
  let escaped = value
    .replace(/\\/g, '\\\\')
    .replace(/"/g, '\\"')
    .replace(/\n/g, '\\n')
    .replace(/\r/g, '\\r')
    .replace(/\t/g, '\\t');
  for (const p of params) {
    escaped = escaped.replaceAll(`{${p.name}}`, `\\(${p.name})`);
  }
  return `"${escaped}"`;
}

function tsL10nObject(entry) {
  return `{ ja: ${tsStr(entry.ja)}, en: ${tsStr(entry.en)}, 'zh-Hant': ${tsStr(entry['zh-Hant'])}, 'zh-Hans': ${tsStr(entry['zh-Hans'])}, ko: ${tsStr(entry.ko)} }`;
}

function ktL10nExpr(entry, params = []) {
  return `L10n(ja = ${ktStr(entry.ja, params)}, en = ${ktStr(entry.en, params)}, zhHant = ${ktStr(entry['zh-Hant'], params)}, zhHans = ${ktStr(entry['zh-Hans'], params)}, ko = ${ktStr(entry.ko, params)})`;
}

function swiftL10nExpr(entry, params = []) {
  return `L10n(${swiftStr(entry.ja, params)}, ${swiftStr(entry.en, params)}, zhHant: ${swiftStr(entry['zh-Hant'], params)}, zhHans: ${swiftStr(entry['zh-Hans'], params)}, ko: ${swiftStr(entry.ko, params)})`;
}

function collectUnreviewed(data, target) {
  const out = [];
  for (const [key, entry] of Object.entries(data.strings)) {
    if (!entry.targets.includes(target)) continue;
    if (entry._unreviewed && entry._unreviewed.length > 0) {
      const sym = entry.symbols?.[target] ?? key;
      out.push([sym, entry._unreviewed]);
    }
  }
  for (const [key, entry] of Object.entries(data.categories)) {
    if (target === 'web' && !entry.web) continue;
    if (entry._unreviewed && entry._unreviewed.length > 0) {
      out.push([`category.${key}`, entry._unreviewed]);
    }
  }
  if (target === 'web') {
    for (const [key, entry] of Object.entries(data.profiles)) {
      if (entry._unreviewed && entry._unreviewed.length > 0) {
        out.push([`profile.${key}`, entry._unreviewed]);
      }
    }
    for (const [key, entry] of Object.entries(data.profilesShort)) {
      if (entry._unreviewed && entry._unreviewed.length > 0) {
        out.push([`profileShort.${key}`, entry._unreviewed]);
      }
    }
    for (const [key, entry] of Object.entries(data.crowd)) {
      if (entry._unreviewed && entry._unreviewed.length > 0) {
        out.push([`crowd.${key}`, entry._unreviewed]);
      }
    }
  }
  return out;
}

function collectMachineTranslatedLangs(data) {
  const langs = new Set();
  for (const section of ['strings', 'categories', 'profiles', 'profilesShort', 'crowd']) {
    for (const entry of Object.values(data[section] ?? {})) {
      if (Array.isArray(entry?._unreviewed)) {
        for (const lang of entry._unreviewed) {
          langs.add(lang);
        }
      }
    }
  }
  return LANGS.filter((l) => langs.has(l));
}

function generateWeb(data) {
  const lines = [
    HEADER,
    '',
    "import type { CategoryId, CrowdLevel, Lang, RouteProfile } from '../domain/types.ts';",
    '',
    '/** Complete five-language UI string entry (assignable to `L10n`). */',
    'export type UiString = Record<Lang, string>;',
    '',
    '/** UI copy. Every string ships in all five UI languages; keys are typed. */',
    'export const STR = {',
  ];

  for (const [key, entry] of Object.entries(data.strings)) {
    if (!entry.targets.includes('web')) continue;
    const sym = entry.symbols?.web ?? key;
    lines.push(`  ${sym}: ${tsL10nObject(entry)},`);
  }

  lines.push('} as const satisfies Record<string, UiString>;');
  lines.push('');
  lines.push('export type StrKey = keyof typeof STR;');
  lines.push('');
  lines.push('/** Format a parameterized UI string from `STR` for `lang`. */');
  lines.push('export function formatStr(key: StrKey, lang: Lang, params: Record<string, string | number>): string {');
  lines.push('  let out: string = STR[key][lang];');
  lines.push('  for (const [name, value] of Object.entries(params)) {');
  lines.push('    out = out.replaceAll(`{${name}}`, String(value));');
  lines.push('  }');
  lines.push('  return out;');
  lines.push('}');
  lines.push('');

  lines.push('export const CATEGORY_LABEL: Record<CategoryId, UiString> = {');
  for (const [key, entry] of Object.entries(data.categories)) {
    if (!entry.web) continue;
    lines.push(`  ${key}: ${tsL10nObject(entry)},`);
  }
  lines.push('};');
  lines.push('');

  lines.push('export const PROFILE_LABEL: Record<RouteProfile, UiString> = {');
  for (const [key, entry] of Object.entries(data.profiles)) {
    lines.push(`  ${key}: ${tsL10nObject(entry)},`);
  }
  lines.push('};');
  lines.push('');

  lines.push('export const PROFILE_SHORT: Record<RouteProfile, UiString> = {');
  for (const [key, entry] of Object.entries(data.profilesShort)) {
    lines.push(`  ${key}: ${tsL10nObject(entry)},`);
  }
  lines.push('};');
  lines.push('');

  lines.push('export const CROWD_LABEL: Record<CrowdLevel, UiString> = {');
  for (const [key, entry] of Object.entries(data.crowd)) {
    lines.push(`  ${key}: ${tsL10nObject(entry)},`);
  }
  lines.push('};');
  lines.push('');

  const machineLangs = collectMachineTranslatedLangs(data);
  lines.push('/** Languages carrying machine-assisted translations under review (for About disclosure). */');
  lines.push(`export const MACHINE_TRANSLATED_LANGS: readonly Lang[] = [${machineLangs.map(tsStr).join(', ')}];`);
  lines.push('');
  lines.push('/** True when `lang` carries machine-assisted UI strings requiring an About disclosure. */');
  lines.push('export function hasMachineTranslations(lang: Lang): boolean {');
  lines.push('  return MACHINE_TRANSLATED_LANGS.includes(lang);');
  lines.push('}');
  lines.push('');

  const unreviewed = collectUnreviewed(data, 'web');
  lines.push('const _UNREVIEWED_STRINGS: Readonly<Record<string, readonly Lang[]>> = {');
  for (const [sym, langs] of unreviewed) {
    lines.push(`  ${tsStr(sym)}: [${langs.map(tsStr).join(', ')}],`);
  }
  lines.push('};');
  lines.push('');
  lines.push('/**');
  lines.push(' * Q8 debug-only inventory of UI string keys carrying machine/initial-draft translations');
  lines.push(' * not yet reviewed by native speakers. Empty in production builds; never render in release UI.');
  lines.push(' */');
  lines.push('export const UNREVIEWED_STRING_KEYS: Readonly<Record<string, readonly Lang[]>> =');
  lines.push("  (import.meta.env ? !import.meta.env.DEV : false) ? {} : _UNREVIEWED_STRINGS;");
  lines.push('');

  return lines.join('\n');
}

function generateAndroid(data) {
  const lines = [
    HEADER,
    '',
    'package dev.kanizu.nav.i18n',
    '',
    'import dev.kanizu.nav.BuildConfig',
    'import dev.kanizu.nav.core.L10n',
    'import dev.kanizu.nav.core.Lang',
    '',
    '/**',
    ' * Five-language UI copy generated from `i18n/strings.json` (shared single source of truth',
    ' * across Web, Android, and iOS). Every key ships in `ja`, `en`, `zh-Hant`, `zh-Hans`, and `ko`.',
    ' */',
    'object Str {',
  ];

  const paramEntries = [];
  for (const [key, entry] of Object.entries(data.strings)) {
    if (!entry.targets.includes('android')) continue;
    const sym = entry.symbols?.android ?? key;
    if (entry.params && entry.params.length > 0) {
      paramEntries.push([sym, entry]);
    } else {
      lines.push(`    val ${sym} = ${ktL10nExpr(entry)}`);
    }
  }

  lines.push('');
  for (const [sym, entry] of paramEntries) {
    const sig = entry.params
      .map((p) => `${p.name}: ${p.type === 'int' ? 'Int' : 'String'}`)
      .join(', ');
    lines.push(`    fun ${sym}(${sig}): L10n = ${ktL10nExpr(entry, entry.params)}`);
  }

  lines.push('');
  lines.push('    fun resultCount(count: Int, lang: Lang): String =');
  lines.push('        (if (count == 1) resultCountOne(count) else resultCountOther(count)).get(lang)');
  lines.push('');

  const machineLangs = collectMachineTranslatedLangs(data);
  lines.push('    /** Languages carrying machine-assisted translations under review (for About disclosure). */');
  lines.push(`    val machineTranslatedLangs: Set<Lang> = setOf(${machineLangs.map((l) => KOTLIN_LANG[l]).join(', ')})`);
  lines.push('');
  lines.push('    /** True when [lang] carries machine-assisted UI strings requiring an About disclosure. */');
  lines.push('    fun hasMachineTranslations(lang: Lang): Boolean = lang in machineTranslatedLangs');
  lines.push('');

  const unreviewed = collectUnreviewed(data, 'android');
  lines.push('    /**');
  lines.push('     * Q8 debug-only inventory of UI string keys carrying machine/initial-draft translations');
  lines.push('     * not yet reviewed by native speakers. Empty in release builds; never render in release UI.');
  lines.push('     */');
  lines.push('    val unreviewedStringKeys: Map<String, List<Lang>> = if (BuildConfig.DEBUG) mapOf(');
  for (const [sym, langs] of unreviewed) {
    lines.push(`        ${ktStr(sym)} to listOf(${langs.map((l) => KOTLIN_LANG[l]).join(', ')}),`);
  }
  lines.push('    ) else emptyMap()');
  lines.push('}');
  lines.push('');

  lines.push('/** Category names for a POI\'s `category`, generated from `i18n/strings.json`. */');
  lines.push('fun categoryLabel(category: String): L10n = when (category) {');
  for (const [key, entry] of Object.entries(data.categories)) {
    if (key === 'other') continue;
    const aliases = (entry.aliases ?? [key]).map((a) => ktStr(a)).join(', ');
    lines.push(`    ${aliases} -> ${ktL10nExpr(entry)}`);
  }
  lines.push(`    else -> ${ktL10nExpr(data.categories.other)}`);
  lines.push('}');
  lines.push('');
  lines.push('/** All static keys of [Str], for the completeness and parity tests. */');
  lines.push('internal fun allStrings(): List<Pair<String, L10n>> =');
  lines.push('    Str::class.java.declaredFields.filter { it.type == L10n::class.java }.map { f ->');
  lines.push('        f.isAccessible = true');
  lines.push('        f.name to f.get(Str) as L10n');
  lines.push('    }');
  lines.push('');
  lines.push('fun L10n.t(lang: Lang): String = get(lang)');
  lines.push('');

  return lines.join('\n');
}

function generateIos(data) {
  const lines = [
    HEADER,
    '',
    '/// Five-language UI copy generated from `i18n/strings.json` (shared single source of truth',
    '/// across Web, Android, and iOS). Every key ships in `ja`, `en`, `zh-Hant`, `zh-Hans`, and `ko`.',
    'enum Str {',
  ];

  const staticSyms = [];
  const paramEntries = [];
  for (const [key, entry] of Object.entries(data.strings)) {
    if (!entry.targets.includes('ios')) continue;
    const sym = entry.symbols?.ios ?? key;
    if (entry.params && entry.params.length > 0) {
      paramEntries.push([sym, entry]);
    } else {
      staticSyms.push(sym);
      lines.push(`    static let ${sym} = ${swiftL10nExpr(entry)}`);
    }
  }

  lines.push('');
  for (const [sym, entry] of paramEntries) {
    const sig = entry.params
      .map((p) => `_ ${p.name}: ${p.type === 'int' ? 'Int' : 'String'}`)
      .join(', ');
    lines.push(`    static func ${sym}(${sig}) -> L10n { ${swiftL10nExpr(entry, entry.params)} }`);
  }

  lines.push('');
  lines.push('    static func resultCount(_ count: Int, _ lang: Lang) -> String {');
  lines.push('        (count == 1 ? resultCountOne(count) : resultCountOther(count)).get(lang)');
  lines.push('    }');
  lines.push('');

  lines.push('    /// All static keys of `Str`, for the completeness and parity tests.');
  lines.push('    static let allStrings: [(String, L10n)] = [');
  for (const sym of staticSyms) {
    lines.push(`        (${swiftStr(sym)}, ${sym}),`);
  }
  lines.push('    ]');
  lines.push('');

  const machineLangs = collectMachineTranslatedLangs(data);
  lines.push('    /// Languages carrying machine-assisted translations under review (for About disclosure).');
  lines.push(`    static let machineTranslatedLangs: Set<Lang> = [${machineLangs.map((l) => SWIFT_LANG[l]).join(', ')}]`);
  lines.push('');
  lines.push('    /// True when `lang` carries machine-assisted UI strings requiring an About disclosure.');
  lines.push('    static func hasMachineTranslations(_ lang: Lang) -> Bool {');
  lines.push('        machineTranslatedLangs.contains(lang)');
  lines.push('    }');
  lines.push('');

  const unreviewed = collectUnreviewed(data, 'ios');
  lines.push('    #if DEBUG');
  lines.push('    /// Q8 debug-only inventory of UI string keys carrying machine/initial-draft translations');
  lines.push('    /// not yet reviewed by native speakers. Empty in release builds; never render in release UI.');
  lines.push('    static let unreviewedStringKeys: [String: [Lang]] = [');
  for (const [sym, langs] of unreviewed) {
    lines.push(`        ${swiftStr(sym)}: [${langs.map((l) => SWIFT_LANG[l]).join(', ')}],`);
  }
  lines.push('    ]');
  lines.push('    #else');
  lines.push('    static let unreviewedStringKeys: [String: [Lang]] = [:]');
  lines.push('    #endif');
  lines.push('}');
  lines.push('');

  lines.push('/// Category names for a POI\'s `category`, generated from `i18n/strings.json`.');
  lines.push('func categoryLabel(_ category: String) -> L10n {');
  lines.push('    switch category {');
  for (const [key, entry] of Object.entries(data.categories)) {
    if (key === 'other') continue;
    const aliases = (entry.aliases ?? [key]).map((a) => swiftStr(a)).join(', ');
    lines.push(`    case ${aliases}: return ${swiftL10nExpr(entry)}`);
  }
  lines.push(`    default: return ${swiftL10nExpr(data.categories.other)}`);
  lines.push('    }');
  lines.push('}');
  lines.push('');

  return lines.join('\n');
}

function main() {
  const args = new Set(process.argv.slice(2));
  const checkOnly = args.has('--check');

  if (!fs.existsSync(SOURCE_PATH)) {
    console.error(`Missing source catalog: ${SOURCE_PATH}`);
    process.exit(1);
  }

  let data;
  try {
    data = JSON.parse(fs.readFileSync(SOURCE_PATH, 'utf8'));
  } catch (err) {
    console.error(`Failed to parse ${SOURCE_PATH}: ${err.message}`);
    process.exit(1);
  }

  const errors = validateCatalog(data);
  if (errors.length > 0) {
    console.error(`Validation failed for i18n/strings.json (${errors.length} error(s)):`);
    for (const err of errors) {
      console.error(`  - ${err}`);
    }
    process.exit(1);
  }

  if (!fs.existsSync(LICENCES_SOURCE_PATH)) {
    console.error(`Missing source licences catalog: ${LICENCES_SOURCE_PATH}`);
    process.exit(1);
  }

  let licencesSourceBuf;
  try {
    licencesSourceBuf = fs.readFileSync(LICENCES_SOURCE_PATH);
    const { entries } = JSON.parse(licencesSourceBuf.toString('utf8'));
    for (const { name, noticeKey, notice } of entries) {
      if (!noticeKey) continue;
      const entry = data.strings[noticeKey];
      if (!entry || entry.en !== notice || ![...VALID_TARGETS].every(t => entry.targets.includes(t))) {
        throw new Error(`${name}: expected shared five-language notice ${noticeKey} and matching English fallback`);
      }
    }
  } catch (err) {
    console.error(`Failed to parse ${LICENCES_SOURCE_PATH}: ${err.message}`);
    process.exit(1);
  }

  const outputs = [
    [WEB_OUT, generateWeb(data)],
    [ANDROID_OUT, generateAndroid(data)],
    [IOS_OUT, generateIos(data)],
  ];

  if (checkOnly) {
    let stale = false;
    for (const [outPath, expected] of outputs) {
      const rel = path.relative(REPO_ROOT, outPath);
      if (!fs.existsSync(outPath)) {
        console.error(`Missing generated file: ${rel}`);
        stale = true;
        continue;
      }
      const actual = fs.readFileSync(outPath, 'utf8');
      if (actual !== expected) {
        console.error(`Out-of-sync generated file: ${rel} (run: node scripts/gen-strings.mjs)`);
        stale = true;
      }
    }
    for (const outPath of LICENCES_OUTPUTS) {
      const rel = path.relative(REPO_ROOT, outPath);
      if (!fs.existsSync(outPath)) {
        console.error(`Missing synced licences file: ${rel}`);
        stale = true;
        continue;
      }
      const actualBuf = fs.readFileSync(outPath);
      if (!actualBuf.equals(licencesSourceBuf)) {
        console.error(`Out-of-sync licences file: ${rel} (run: node scripts/gen-strings.mjs)`);
        stale = true;
      }
    }
    if (stale) {
      process.exit(1);
    }
    console.log(
      `OK: i18n/strings.json validated (${Object.keys(data.strings).length} strings, ${Object.keys(data.categories).length} categories, 5 languages) and all 3 shell string & licences outputs are in sync.`,
    );
    return;
  }

  for (const [outPath, content] of outputs) {
    fs.mkdirSync(path.dirname(outPath), { recursive: true });
    fs.writeFileSync(outPath, content, 'utf8');
    console.log(`Generated ${path.relative(REPO_ROOT, outPath)}`);
  }
  for (const outPath of LICENCES_OUTPUTS) {
    fs.mkdirSync(path.dirname(outPath), { recursive: true });
    fs.writeFileSync(outPath, licencesSourceBuf);
    console.log(`Synced ${path.relative(REPO_ROOT, outPath)}`);
  }
}

main();
