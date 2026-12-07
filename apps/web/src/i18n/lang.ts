import type { L10n, Lang, Locale } from '../domain/types.ts';

/** The five UI languages, in picker order. */
export const LANGS: readonly Lang[] = ['ja', 'en', 'zh-Hant', 'zh-Hans', 'ko'];

/** Each language named in itself, as the picker shows it. */
export const AUTONYM: Record<Lang, string> = {
  ja: '日本語',
  en: 'English',
  'zh-Hant': '繁體中文',
  'zh-Hans': '简体中文',
  ko: '한국어',
};

/**
 * A BCP-47 tag as the Rust core reads it (`Lang::parse`): zh-TW/zh-HK/zh-MO are
 * Traditional, any other zh Simplified; empty is Japanese, anything else English.
 */
export function parseLang(tag: string | null | undefined): Lang {
  const parts = (tag ?? '').trim().toLowerCase().split(/[-_]/);
  switch (parts[0]) {
    case '':
    case 'ja':
      return 'ja';
    case 'ko':
      return 'ko';
    case 'zh':
      return parts.slice(1).some((p) => p === 'hant' || p === 'tw' || p === 'hk' || p === 'mo') ? 'zh-Hant' : 'zh-Hans';
    default:
      return 'en';
  }
}

/** Legacy 2-language locale for Rust `nav.*` calls until PR-F7 adds 5-language guidance: Japanese for `ja`, English otherwise. */
export function uiLocale(lang: Lang): Locale {
  return lang === 'ja' ? 'ja' : 'en';
}

/** Package or UI text for `lang`, falling back to English (or Japanese) if an optional language slot is absent. */
export function pickL10n(text: L10n, lang: Lang): string {
  return text[lang] || (lang === 'ja' ? text.ja : text.en) || text.ja;
}

/**
 * The Japanese physical-signage second line: the `ja` text, when the UI is not Japanese,
 * the shown name differs from it, and it is a real sign (not a generic label or a stand-in).
 */
export function secondaryJa(text: L10n, lang: Lang): string | undefined {
  if (lang === 'ja' || text._generic || text._fallback?.includes('ja') || !text.ja) return undefined;
  return pickL10n(text, lang) !== text.ja ? text.ja : undefined;
}
