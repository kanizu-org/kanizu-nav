import type { Lang, StationMeta } from '../domain/types.ts';
import { formatStr, hasMachineTranslations, STR, UNREVIEWED_STRING_KEYS } from '../i18n/strings.ts';
import licencesData from './licences.json' with { type: 'json' };

export const APP_VERSION = '0.1.0';

export type LegalDocumentKind = 'terms' | 'privacy' | 'contact';

export interface LegalDocument {
  kind: LegalDocumentKind;
  title: string;
  badge: string;
  body: string;
}

export interface TutorialCardData {
  index: number;
  title: string;
  body: string;
  placeholderCaption: string;
  icon: 'map' | 'route' | 'turns' | 'position';
}

export interface LicenceEntry {
  name: string;
  license: string;
  category: string;
  notice: string;
}

export type MenuSectionId = 'language' | 'mySpots' | 'about' | 'developer';

export interface MenuSectionsConfig {
  sections: MenuSectionId[];
  showDeveloper: boolean;
  showMachineTranslationDisclosure: boolean;
}

/**
 * Returns true only in Vite development builds. Production builds statically
 * evaluate `import.meta.env.DEV` to `false`, excluding the Developer menu group.
 */
export function isDevBuild(env: { DEV?: boolean } | undefined = import.meta.env): boolean {
  return Boolean(env?.DEV);
}

export function getMenuSections(isDev: boolean, lang: Lang): MenuSectionsConfig {
  const sections: MenuSectionId[] = ['language', 'mySpots', 'about'];
  if (isDev) sections.push('developer');
  return {
    sections,
    showDeveloper: isDev,
    showMachineTranslationDisclosure: hasMachineTranslations(lang),
  };
}

export function getLegalDocument(kind: LegalDocumentKind, lang: Lang): LegalDocument {
  const badge = STR.legalPlaceholderBadge[lang];
  switch (kind) {
    case 'terms':
      return {
        kind,
        title: STR.termsOfUse[lang],
        badge,
        body: STR.termsPlaceholderBody[lang],
      };
    case 'privacy':
      return {
        kind,
        title: STR.privacyPolicy[lang],
        badge,
        body: STR.privacyPlaceholderBody[lang],
      };
    case 'contact':
      return {
        kind,
        title: STR.contactFeedback[lang],
        badge,
        body: STR.contactPlaceholderBody[lang],
      };
  }
}

export function getTutorialCards(lang: Lang): TutorialCardData[] {
  const caption = STR.tutorialPlaceholderCaption[lang];
  return [
    {
      index: 0,
      title: STR.tutorialCard1Title[lang],
      body: STR.tutorialCard1Body[lang],
      placeholderCaption: caption,
      icon: 'map',
    },
    {
      index: 1,
      title: STR.tutorialCard2Title[lang],
      body: STR.tutorialCard2Body[lang],
      placeholderCaption: caption,
      icon: 'route',
    },
    {
      index: 2,
      title: STR.tutorialCard3Title[lang],
      body: STR.tutorialCard3Body[lang],
      placeholderCaption: caption,
      icon: 'turns',
    },
    {
      index: 3,
      title: STR.tutorialCard4Title[lang],
      body: STR.tutorialCard4Body[lang],
      placeholderCaption: caption,
      icon: 'position',
    },
  ];
}

export function formatContentVersion(meta: StationMeta | null | undefined, lang: Lang): string {
  if (!meta || (!meta.schemaVersion && meta.generation == null)) {
    return STR.contentVersionUnloaded[lang];
  }
  const schema = meta.schemaVersion && meta.schemaVersion.trim().length > 0 ? meta.schemaVersion : '1.0';
  const gen = meta.generation ?? 0;
  return formatStr('contentVersionFormat', lang, { schema, gen });
}

export function getUnreviewedKeysForLang(lang: Lang, isDev: boolean = isDevBuild()): string[] {
  if (!isDev) return [];
  return Object.entries(UNREVIEWED_STRING_KEYS)
    .filter(([, langs]) => langs.includes(lang))
    .map(([key]) => key)
    .sort();
}

/** Stage 1 serves one non-synthetic provider: Toei via ODPT. */
export function trainCredit(lang: Lang, simulated: boolean, attributionId?: string) {
  if (simulated) return STR.journeyCredit[lang];
  return attributionId && attributionId !== 'synthetic' ? STR.toeiCredit[lang] : undefined;
}

export function getLicenceEntries(lang: Lang = 'en'): readonly LicenceEntry[] {
  return licencesData.entries.map(entry => entry.noticeKey
    ? { ...entry, notice: STR[entry.noticeKey as keyof typeof STR][lang] }
    : entry);
}
