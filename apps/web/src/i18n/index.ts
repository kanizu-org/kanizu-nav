import { useCallback } from 'react';
import type { L10n } from '../domain/types.ts';
import { useApp } from '../state/store.ts';
import { pickL10n } from './lang.ts';
import { STR, type StrKey } from './strings.ts';

export { AUTONYM, LANGS, parseLang, pickL10n, secondaryJa, uiLocale } from './lang.ts';

/** "4件" / "4 results" / "1 result". */
export function countLabel(n: number, locale: 'ja' | 'en'): string {
  return locale === 'ja' ? `${n}件` : `${n} ${n === 1 ? 'result' : 'results'}`;
}

/**
 * `t('key')` for UI copy (Japanese or English chrome), `t(l10n)` for data that carries its own
 * translations, resolved for the five-language `lang`.
 */
export function useT() {
  const locale = useApp((s) => s.locale);
  const lang = useApp((s) => s.lang);
  const t = useCallback((key: StrKey | L10n): string => (typeof key === 'string' ? STR[key][locale] : pickL10n(key, lang)), [locale, lang]);
  return { t, locale, lang };
}
