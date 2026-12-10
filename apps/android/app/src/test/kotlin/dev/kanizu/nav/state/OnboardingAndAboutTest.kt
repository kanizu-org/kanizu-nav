package dev.kanizu.nav.state

import dev.kanizu.nav.core.L10n
import dev.kanizu.nav.core.Lang
import dev.kanizu.nav.core.PackageInfo
import dev.kanizu.nav.i18n.Str
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class OnboardingAndAboutTest {
    @Test
    fun release_mode_excludes_developer_group_and_debug_mode_includes_it() {
        for (lang in Lang.entries) {
            val releaseConfig = AboutContent.menuSections(isDebugBuild = false, lang = lang)
            assertFalse("release mode must exclude Developer group for $lang", releaseConfig.showDeveloper)
            assertFalse(
                "release sections must not contain Developer for $lang",
                MenuSectionId.Developer in releaseConfig.sections,
            )
            assertTrue(MenuSectionId.About in releaseConfig.sections)
            assertTrue(AboutContent.unreviewedKeysForLang(lang, isDebugBuild = false).isEmpty())

            val debugConfig = AboutContent.menuSections(isDebugBuild = true, lang = lang)
            assertTrue("debug mode must include Developer group for $lang", debugConfig.showDeveloper)
            assertTrue(
                "debug sections must contain Developer for $lang",
                MenuSectionId.Developer in debugConfig.sections,
            )
        }
    }

    @Test
    fun station_switcher_ships_in_every_build_above_about() {
        for (lang in Lang.entries) {
            for (isDebugBuild in listOf(false, true)) {
                val sections = AboutContent.menuSections(isDebugBuild = isDebugBuild, lang = lang).sections
                val stations = sections.indexOf(MenuSectionId.Stations)
                assertTrue("Stations section missing for $lang (debug=$isDebugBuild)", stations >= 0)
                assertTrue("Stations must sit above About for $lang", stations < sections.indexOf(MenuSectionId.About))
                assertEquals("Stations must follow Language for $lang", sections.indexOf(MenuSectionId.Language) + 1, stations)
            }
        }
    }

    @Test
    fun terms_consent_and_tutorial_completion_persist_across_recreation() {
        val prefs = InMemoryOnboardingStore()

        // First launch: consent not yet accepted, tutorial waits until consent.
        val firstLaunch = OnboardingCoordinator(prefs)
        assertFalse(firstLaunch.state.value.termsAccepted)
        assertFalse(firstLaunch.state.value.tutorialSeen)
        assertFalse(firstLaunch.state.value.tutorialOpen)

        // Accepting terms persists consent and opens the 4-card tutorial automatically.
        firstLaunch.acceptTerms()
        assertTrue(firstLaunch.state.value.termsAccepted)
        assertFalse(firstLaunch.state.value.tutorialSeen)
        assertTrue(firstLaunch.state.value.tutorialOpen)
        assertTrue(prefs.getTermsAccepted())
        assertFalse(prefs.getTutorialSeen())

        // Relaunching before completing tutorial keeps terms accepted and resumes tutorial.
        val relaunchMidOnboarding = OnboardingCoordinator(prefs)
        assertTrue(relaunchMidOnboarding.state.value.termsAccepted)
        assertFalse(relaunchMidOnboarding.state.value.tutorialSeen)
        assertTrue(relaunchMidOnboarding.state.value.tutorialOpen)

        // Completing tutorial persists completion and closes it.
        relaunchMidOnboarding.completeTutorial()
        assertTrue(relaunchMidOnboarding.state.value.tutorialSeen)
        assertFalse(relaunchMidOnboarding.state.value.tutorialOpen)
        assertTrue(prefs.getTutorialSeen())

        // Subsequent relaunch does not show either modal.
        val relaunchAfter = OnboardingCoordinator(prefs)
        assertTrue(relaunchAfter.state.value.termsAccepted)
        assertTrue(relaunchAfter.state.value.tutorialSeen)
        assertFalse(relaunchAfter.state.value.tutorialOpen)

        // "How to Use" re-opens tutorial on demand without resetting persistence.
        relaunchAfter.openTutorial()
        assertTrue(relaunchAfter.state.value.tutorialOpen)
        relaunchAfter.completeTutorial()
        assertFalse(relaunchAfter.state.value.tutorialOpen)
        assertTrue(prefs.getTutorialSeen())

        assertEquals("kanizu_terms_accepted_v1", OnboardingPrefsKeys.TERMS_ACCEPTED)
        assertEquals("kanizu_tutorial_seen_v1", OnboardingPrefsKeys.TUTORIAL_SEEN)
    }

    @Test
    fun q8_machine_translation_disclosure_shown_only_for_unreviewed_languages() {
        for (reviewed in listOf(Lang.Ja, Lang.En)) {
            assertFalse("Q8 disclosure must stay hidden for $reviewed", Str.hasMachineTranslations(reviewed))
            val releaseConfig = AboutContent.menuSections(isDebugBuild = false, lang = reviewed)
            assertFalse(releaseConfig.showMachineTranslationDisclosure)
            assertTrue(AboutContent.unreviewedKeysForLang(reviewed, isDebugBuild = true).isEmpty())
        }

        for (machine in listOf(Lang.ZhHant, Lang.ZhHans, Lang.Ko)) {
            assertTrue("Q8 disclosure must appear for $machine", Str.hasMachineTranslations(machine))
            val releaseConfig = AboutContent.menuSections(isDebugBuild = false, lang = machine)
            assertTrue(releaseConfig.showMachineTranslationDisclosure)
            val debugKeys = AboutContent.unreviewedKeysForLang(machine, isDebugBuild = true)
            assertTrue("expected unreviewed keys in debug for $machine", debugKeys.isNotEmpty())
        }
    }

    @Test
    fun bundled_legal_tutorial_and_licence_content_resolves_non_empty_for_all_five_languages() {
        val licences = AboutContent.loadLicences()
        assertTrue("expected bundled licences.json to contain entries", licences.size >= 10)
        for (entry in licences) {
            assertTrue("licence name blank", entry.name.isNotBlank())
            assertTrue("licence SPDX blank for ${entry.name}", entry.license.isNotBlank())
        }

        val sampleStation = PackageInfo(
            stationId = "demo-station",
            name = L10n(ja = "中央駅", en = "Central Station"),
            generation = 3,
            schemaVersion = "1.4",
        )

        for (lang in Lang.entries) {
            for (kind in LegalDocumentKind.entries) {
                val doc = AboutContent.legalDocument(kind, lang)
                assertTrue("$kind title blank for $lang", doc.title.isNotBlank())
                assertTrue("$kind badge blank for $lang", doc.badge.isNotBlank())
                assertTrue("$kind body blank for $lang", doc.body.isNotBlank())
            }

            val cards = AboutContent.tutorialCards(lang)
            assertEquals("expected 4 tutorial cards for $lang", 4, cards.size)
            for (card in cards) {
                assertTrue("card ${card.index} title blank for $lang", card.title.isNotBlank())
                assertTrue("card ${card.index} body blank for $lang", card.body.isNotBlank())
                assertTrue("card ${card.index} caption blank for $lang", card.placeholderCaption.isNotBlank())
            }

            val loadedVersion = AboutContent.contentVersionText(sampleStation, lang)
            assertTrue(loadedVersion.contains("1.4"))
            assertTrue(loadedVersion.contains("3"))
            assertFalse(loadedVersion.contains('{'))

            val unloadedVersion = AboutContent.contentVersionText(null, lang)
            assertTrue(unloadedVersion.isNotBlank())
        }
    }
}
