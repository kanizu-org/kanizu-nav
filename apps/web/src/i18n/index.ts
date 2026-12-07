import { useCallback } from 'react';
import type { L10n, Lang } from '../domain/types.ts';
import { useApp } from '../state/store.ts';
import { pickL10n } from './lang.ts';
import { formatStr, STR, type StrKey } from './strings.ts';

export { AUTONYM, LANGS, parseLang, pickL10n, secondaryJa, uiLocale } from './lang.ts';
export { formatStr, hasMachineTranslations, MACHINE_TRANSLATED_LANGS, UNREVIEWED_STRING_KEYS } from './strings.ts';

/** "4件" / "4 results" / "1 result" / "4 筆結果" / "4 条结果" / "4건". */
export function countLabel(n: number, lang: Lang): string {
  return formatStr(n === 1 ? 'countLabelOne' : 'countLabelOther', lang, { count: n });
}

/**
 * `t('key')` for five-language UI copy (`ja`, `en`, `zh-Hant`, `zh-Hans`, `ko`),
 * `t(l10n)` for data that carries its own translations, resolved for `lang`.
 */
export function useT() {
  const locale = useApp((s) => s.locale);
  const lang = useApp((s) => s.lang);
  const t = useCallback((key: StrKey | L10n): string => (typeof key === 'string' ? STR[key][lang] : pickL10n(key, lang)), [lang]);
  return { t, locale, lang };
}
