'use client';

import { createContext, useCallback, useContext, useLayoutEffect, useMemo, useState, type ReactNode } from 'react';

import { translate, type Lang, type StringKey, type Vars } from '@/lib/strings';

/** A display preference, not a secret: it may outlive the tab. */
const LANG_KEY = 'stanavi.ops.lang';

interface Locale {
  lang: Lang;
  setLang(lang: Lang): void;
  /** The string for `key` in the current language, with `{name}` placeholders filled from `vars`. */
  t(key: StringKey, vars?: Vars): string;
}

const Context = createContext<Locale | null>(null);

export function useLocale(): Locale {
  const value = useContext(Context);
  if (!value) throw new Error('useLocale must be used inside <LocaleProvider>');
  return value;
}

export function LocaleProvider({ children }: { children: ReactNode }) {
  const [lang, setLangState] = useState<Lang>('en');

  // Before the first paint, so a Japanese-speaking operator never sees English flash by.
  useLayoutEffect(() => {
    try {
      const stored = localStorage.getItem(LANG_KEY);
      if (stored === 'ja' || stored === 'en') setLangState(stored);
    } catch {
      // Storage is unavailable: the choice lasts for this page.
    }
  }, []);

  useLayoutEffect(() => {
    document.documentElement.lang = lang;
  }, [lang]);

  const setLang = useCallback((next: Lang) => {
    setLangState(next);
    try {
      localStorage.setItem(LANG_KEY, next);
    } catch {
      // As above.
    }
  }, []);

  const value = useMemo<Locale>(() => ({ lang, setLang, t: (key, vars) => translate(lang, key, vars) }), [lang, setLang]);
  return <Context.Provider value={value}>{children}</Context.Provider>;
}
