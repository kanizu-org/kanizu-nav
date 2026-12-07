import assert from 'node:assert/strict';
import {
  APP_VERSION,
  formatContentVersion,
  getLegalDocument,
  getLicenceEntries,
  getMenuSections,
  getTutorialCards,
  getUnreviewedKeysForLang,
  isDevBuild,
  type LegalDocumentKind,
} from '../src/data/aboutContent.ts';
import type { Lang, StationMeta } from '../src/domain/types.ts';
import { LANGS } from '../src/i18n/lang.ts';
import { hasMachineTranslations } from '../src/i18n/strings.ts';
import {
  createMemoryStorage,
  OnboardingController,
  TERMS_ACCEPTED_KEY,
  TUTORIAL_SEEN_KEY,
} from '../src/state/onboarding.ts';

// 1. Release builds (`isDev === false`) strictly exclude the Developer group; dev builds include it.
assert.equal(isDevBuild({ DEV: false }), false);
assert.equal(isDevBuild({ DEV: true }), true);
assert.equal(isDevBuild(undefined), false);

for (const lang of LANGS) {
  const releaseConfig = getMenuSections(false, lang);
  assert.equal(releaseConfig.showDeveloper, false, `release mode must exclude Developer group for ${lang}`);
  assert.ok(!releaseConfig.sections.includes('developer'), `release sections must omit developer for ${lang}`);
  assert.ok(releaseConfig.sections.includes('about'), `release sections must include about for ${lang}`);
  assert.deepEqual(getUnreviewedKeysForLang(lang, false), [], `release mode must return no unreviewed keys for ${lang}`);

  const devConfig = getMenuSections(true, lang);
  assert.equal(devConfig.showDeveloper, true, `dev mode must include Developer group for ${lang}`);
  assert.ok(devConfig.sections.includes('developer'), `dev sections must include developer for ${lang}`);
}

// 2. First-run Terms consent and 4-card tutorial completion persist across store re-creation.
assert.equal(TERMS_ACCEPTED_KEY, 'kanizu_terms_accepted_v1');
assert.equal(TUTORIAL_SEEN_KEY, 'kanizu_tutorial_seen_v1');

const storage = createMemoryStorage();
const firstLaunch = new OnboardingController(storage, '');
assert.deepEqual(firstLaunch.getSnapshot(), {
  termsAccepted: false,
  tutorialSeen: false,
  tutorialOpen: false,
});

// Accepting terms persists consent and automatically opens the tutorial.
const afterAgree = firstLaunch.acceptTerms();
assert.deepEqual(afterAgree, {
  termsAccepted: true,
  tutorialSeen: false,
  tutorialOpen: true,
});
assert.equal(storage.getItem(TERMS_ACCEPTED_KEY), 'true');
assert.equal(storage.getItem(TUTORIAL_SEEN_KEY), null);

// Reloading before completing tutorial keeps consent accepted and resumes the tutorial.
const reloadMidOnboarding = new OnboardingController(storage, '');
assert.deepEqual(reloadMidOnboarding.getSnapshot(), {
  termsAccepted: true,
  tutorialSeen: false,
  tutorialOpen: true,
});

// Completing tutorial persists completion and closes it.
const afterTutorial = reloadMidOnboarding.completeTutorial();
assert.deepEqual(afterTutorial, {
  termsAccepted: true,
  tutorialSeen: true,
  tutorialOpen: false,
});
assert.equal(storage.getItem(TUTORIAL_SEEN_KEY), 'true');

// Subsequent reload shows neither modal.
const reloadAfter = new OnboardingController(storage, '');
assert.deepEqual(reloadAfter.getSnapshot(), {
  termsAccepted: true,
  tutorialSeen: true,
  tutorialOpen: false,
});

// "How to Use" re-opens tutorial on demand without clearing persisted flags.
const reopened = reloadAfter.openTutorial();
assert.equal(reopened.tutorialOpen, true);
assert.equal(reopened.termsAccepted, true);
reloadAfter.completeTutorial();
assert.equal(reloadAfter.getSnapshot().tutorialOpen, false);

// Automated headless override `?skipOnboarding=1` bypasses first-run modals without touching storage.
const headless = new OnboardingController(createMemoryStorage(), '?skipOnboarding=1');
assert.deepEqual(headless.getSnapshot(), {
  termsAccepted: true,
  tutorialSeen: true,
  tutorialOpen: false,
});

// 3. Q8 machine-translation About disclosure appears for zh-Hant/zh-Hans/ko and stays hidden for ja/en.
const reviewedLangs: Lang[] = ['ja', 'en'];
const machineLangs: Lang[] = ['zh-Hant', 'zh-Hans', 'ko'];

for (const lang of reviewedLangs) {
  assert.equal(hasMachineTranslations(lang), false, `Q8 disclosure must stay hidden for ${lang}`);
  assert.equal(getMenuSections(false, lang).showMachineTranslationDisclosure, false);
  assert.deepEqual(getUnreviewedKeysForLang(lang, true), []);
}

for (const lang of machineLangs) {
  assert.equal(hasMachineTranslations(lang), true, `Q8 disclosure must appear for ${lang}`);
  assert.equal(getMenuSections(false, lang).showMachineTranslationDisclosure, true);
  assert.ok(getUnreviewedKeysForLang(lang, true).length > 0, `expected unreviewed keys for ${lang}`);
}

// 4. Bundled offline legal documents, 4 tutorial cards, licences, and version rows resolve cleanly in all 5 languages.
assert.ok(APP_VERSION.trim().length > 0, 'APP_VERSION must be non-empty');

const licences = getLicenceEntries();
assert.ok(licences.length >= 10, `expected >= 10 bundled licence entries, got ${licences.length}`);
for (const entry of licences) {
  assert.ok(entry.name.trim().length > 0, 'licence entry name must not be blank');
  assert.ok(entry.license.trim().length > 0, `licence SPDX must not be blank for ${entry.name}`);
}

const sampleMeta: StationMeta = {
  id: 'demo-station',
  name: { ja: '中央駅', en: 'Central Station' },
  source: 'knznav',
  credits: [],
  schemaVersion: '1.4',
  generation: 2,
};

const docKinds: LegalDocumentKind[] = ['terms', 'privacy', 'contact'];
for (const lang of LANGS) {
  for (const kind of docKinds) {
    const doc = getLegalDocument(kind, lang);
    assert.ok(doc.title.trim().length > 0, `${kind} title blank for ${lang}`);
    assert.ok(doc.badge.trim().length > 0, `${kind} badge blank for ${lang}`);
    assert.ok(doc.body.trim().length > 0, `${kind} body blank for ${lang}`);
  }

  const cards = getTutorialCards(lang);
  assert.equal(cards.length, 4, `expected 4 tutorial cards for ${lang}`);
  for (const card of cards) {
    assert.ok(card.title.trim().length > 0, `tutorial card ${card.index} title blank for ${lang}`);
    assert.ok(card.body.trim().length > 0, `tutorial card ${card.index} body blank for ${lang}`);
    assert.ok(card.placeholderCaption.trim().length > 0, `tutorial card ${card.index} caption blank for ${lang}`);
  }

  const loadedVersion = formatContentVersion(sampleMeta, lang);
  assert.ok(loadedVersion.includes('1.4'), `expected schema 1.4 in ${loadedVersion}`);
  assert.ok(loadedVersion.includes('2'), `expected generation 2 in ${loadedVersion}`);
  assert.ok(!loadedVersion.includes('{') && !loadedVersion.includes('}'), `unsubstituted placeholder in ${loadedVersion}`);

  const unloadedVersion = formatContentVersion(null, lang);
  assert.ok(unloadedVersion.trim().length > 0, `unloaded version blank for ${lang}`);
}

console.log(
  `OK: Web PR-F10 onboarding, About/Legal/Licences, Q8 disclosure, and release Developer-group gate passed (${LANGS.length} languages, ${licences.length} licences).`,
);
