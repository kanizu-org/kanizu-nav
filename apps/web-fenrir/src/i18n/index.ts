import { useCallback } from 'react';
import type { L10n } from '../domain/types.ts';
import { useApp } from '../state/store.ts';
import { STR, type StrKey } from './strings.ts';

/** "4件" / "4 results" / "1 result". */
export function countLabel(n: number, locale: 'ja' | 'en'): string {
  return locale === 'ja' ? `${n}件` : `${n} ${n === 1 ? 'result' : 'results'}`;
}

/** `t('key')` for UI copy, `t(l10n)` for data that carries its own translations. */
export function useT() {
  const locale = useApp((s) => s.locale);
  const t = useCallback((key: StrKey | L10n): string => (typeof key === 'string' ? STR[key][locale] : key[locale]), [locale]);
  return { t, locale };
}
